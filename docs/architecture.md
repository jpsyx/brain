# Architecture

`brain` is a small Rust CLI that browses one selected PARA-organized workspace
(projects / areas / resources, plus the user-managed `capture/` in-basket that
feeds them) and acts as the single terminal entry point for the user's
knowledge and task workflows.

As of the tasks↔brain merge, `brain` is the single CLI for both the second
brain and the task system; the standalone `tasks` binary is gone. Its two
execution surfaces are a persistent TUI and short-lived command families:

- **Bare `brain`** (and interactive `brain tasks …` routes) opens a
  **persistent shell**
  (`tui/`) with **three main views**: the **tasks view** (task management,
  agenda, triage) and the **brain-directory search view**
  (fuzzy-pick over the selected root), and the **logs view** (scrollable
  diagnostics), plus one optional app-level **brain panel** (interactive manual
  sessions, ephemeral skill sessions, and background receiver runs in PTYs). You
  switch main views with `Ctrl+L`/`Ctrl+H` (cycle) or `Ctrl+T`/`Ctrl+B` (jump);
  admitted sessions persist across view switches, every admitted session
  (including Main and Receiver) can be closed, and the panel collapses to
  full-width main-view geometry when zero sessions are open. The
  process owns the terminal until you quit and keeps UUID-scoped SQLite state
  for frontend sessions, completion delivery, and panel layout. Claude may
  resume an eligible transcript no live process holds, Codex may resume when its
  exact rollout remains on disk, and pi may resume when its exact session file
  does. Missing evidence permits a fresh manual conversation only after
  Brain checks ownership of the saved ID.
  See
  [glossary.md](glossary.md) for the main-view / sub-view / panel vocabulary.
- **Short-lived command families** cover non-TUI task utilities, config, env,
  workspace, portable users, sync, personalization, skills, server/receiver,
  habits, checks, reindexing, note search (`brain search`), and the workspace
  snapshot (`brain stats`). They mutate or report through their focused handlers, then
  exit without opening the persistent shell. `brain tasks complete`,
  `brain tasks add`, `brain tasks set`, `brain tasks doctor`, and
  `brain tasks --no-tui` are short-lived; `brain tasks search` opens the
  persistent TUI.

There are **no** shell-mutating one-shot commands: no `cd`, `msg`, or
per-bucket search subcommand. Freeform note search is `brain search`, a
short-lived read-only command. Interactive
file-open, Finder-reveal, PDF, trash, and agent-launch actions happen inside
the persistent shell by spawning processes. The binary therefore needs no
parent-shell cooperation, wrapper, or plan protocol.

## Outside the binary: Pigeon (work in progress)

`pigeon/` is a separate pnpm project, not part of the Rust build: Pigeon, a
branded pi harness for brain work, built on `@avandar/aiviary-core`. Nothing in
`src/` launches or references it yet. See [pigeon.md](pigeon.md).

## One binary, run directly

```
user types `brain …`
  └─→ run.sh
       ├─ rebuilds the binary if any Cargo.toml or any .rs file under src/
       │    or crates/ is newer (cargo build --release; build chatter →
       │    stderr), then refreshes the binary's mtime so a change cargo
       │    does not relink for cannot rebuild on every launch
       └─ exec target/release/brain "$@"   (forwards every argument)

the binary:
  ├─ ordinary run → writes a timestamped log under `~/.cache/brain/logs/`; `--verbose` mirrors logs to stdout
  ├─ server/receiver status, receiver url, receiver details/email/phone → literal
  │    read-only probe, no run log or repair
  ├─ help / version → print and exit without opening the TUI
  ├─ tasks complete / doctor / --no-tui → mutation, health check, or plain output
  ├─ tasks search → opens the persistent TUI with a custom task search
  ├─ config / env / workspace / user → selected configuration or registry management
  ├─ sync / personalization / skills → focused setup, reporting, or mutation
  ├─ server / receiver / habits / checks / reindexing → focused handlers
  └─ bare brain and other interactive task routes → persistent TUI on /dev/tty
```

Help and version exit without opening the TUI. After these explicit exits,
bare `brain` and interactive task routes open the persistent TUI.

The intentional stdout families are `config/env/version`, `workspace list`,
`receiver` details and `receiver email` / `receiver phone` addresses,
`server status`, `server release`, explicit plain-task output, and help. `--verbose` mirrors logs to stdout for
non-TUI commands. Clap errors and diagnostics go to stderr. The TUI renders to
`/dev/tty`; TUI runs keep stdout quiet and expose the log through the tasks
command palette.
`brain logs path`, `brain logs list`, and `brain logs search` also print
intentional stdout output (clean paths, tables, or JSON only, with progress
and errors on stderr). The binary
opens files, cds its own PTY, launches the selected agent frontend, and reveals in Finder itself,
from inside the running shell. See [decisions.md](decisions.md) for why Brain
needs no wrapper or plan protocol, and [integrations.md](integrations.md) for
the launch/handoff detail.

## High-level data flow (inside the binary)

```
argv
 └─→ Cli::parse                          (cli/)
      ├─→ help / -v / --version / Cmd::Version
      │    └─→ print and exit before workspace bootstrap or command gates
      ├─→ logging::init_with             (ordinary runs: early init before recovery
      │    └─→ classify ProcessRole and tentative workspace slug, open a
      │         `~/.cache/brain/logs/` file, install the panic hook; read-only
      │         status probes and `Cmd::Logs` create no run log file)
      ├─→ startup_migration::recover_interrupted_pull, then run_current
      │    └─→ migrate by version, clean obsolete machine state, and reconcile
      │         managed artifacts in every existing configured workspace
      ├─→ status classifier              (server/receiver status and the receiver
      │                                   details/address routes skip write boundaries)
      ├─→ logging::bind_workspace        (after bootstrap: atomic rename onto the
      │    └─→ canonical workspace slug, one inode per run)
      ├─→ workspace::bootstrap            (explicit per-invocation policy)
      │    ├─ context-free/internal → no registry, root, or prompt
      │    ├─ create/attach/remove/repair → registry capability only
      │    ├─ receiver status/url/details/email/phone → read-only selected context,
      │    │    no bootstrap-time readiness repair, users transaction recovery,
      │    │    or skills render
      │    └─ ordinary command → migrate only without a valid v2 registry,
      │         select once, validate readiness, repair interactively,
      │         return CommandContext
      └─→ command::dispatch::run          (focused handlers under command/)
           ├─→ configuration / sync / server / workspace / reindex handlers
           └─→ settings::ensure_markdown_to_pdf (tasks/TUI prerequisite gate)
           ├─ no subcommand ─────────→ tasks_launch(default view) → tui::run_tui
           │                                                      (configured startup target)
           └─ Cmd::Tasks(rest)       ─→ TasksCli::parse_from(rest) → tasks_launch:
                                          complete → complete::run (native CSV completion,
                                                       then tasks::agenda re-syncs the day's agenda)
                                          sync-agenda → command::tasks::sync_agenda (agenda sync alone)
                                          add      → add::create_in_workspace
                                          set      → set::set_in_workspace (pure set::plan decides)
                                          doctor   → doctor::run_doctor
                                          --no-tui → plain::print_plain
                                          search   → CustomSearch → tui::run_tui
                                          else     → tui::run_tui (MERGED SHELL)

Empty-workspace startup is handled at `command::tasks::prepare_empty_workspace`.
It waits for a configured pull when the selected root contains only setup
metadata (including the managed `.agents/skills` registry), initializes the portable
config, task stores, lookup CSVs, counters,
and the scaffold directories (`capture/` plus the four PARA buckets and
`tasks/`), then publishes the initialized tree with a configured
push before the task CSVs are loaded. The `capture/` in-basket is additionally
ensured on every workspace-resolving command
(`workspace::ensure_capture_directory`) and provisioned for every registered
workspace by the `capture_directory` startup migration, so it is never absent
on a workspace that predates it. It is also the one bucket Brain writes into
on the user's behalf, through the palette's capture-note command
(`capture_note.rs`).

tui::run_tui(TuiLaunch) (thin persistent-shell facade)
 ├─→ command::tasks::browse converts the task clap DTO once into owned
 │   TaskViewOptions, then moves the resolved view, task rows, selector state,
 │   and workspace context into TuiLaunch
 └─→ TuiRuntime::start(TuiLaunch)
      ├─→ named startup stages own singleton, live ownership, server lease, terminal,
      │   App/session state, watcher, and periodic puller
      ├─→ command_context.workspace.root()   (immutable selected root snapshot)
      ├─→ build_search(brain_root)            (entry::collect over all buckets → picker::App)
      ├─→ resolve `default_tui_view`           (tasks / brain directory / brain panel;
      │                                        empty tasks use brain directory on the left)
      └─→ tick → draw → poll/read → application update
       ├─ agent::SessionStore: reap dead locks, scoped resume / claim or register
       ├─ BrainPanelState owns one AgentController per live main or additional tab
       │    ├─ access::AccessPolicy snapshots trusted portable mode/root/actor
       │    ├─ agent::{ClaudeFrontend,CodexFrontend,PiFrontend} translate semantic operations
       │    ├─ agent::registry owns construction, lifecycle, health, and compatibility metadata
       │    └─ PtyPane clears inherited env, spawns the complete spec, and carries bytes
       ├─ Ctrl+L/H cycle views, Ctrl+T/B jump; Alt+H/L switch panel focus
       ├─ Ctrl+P opens the one global command palette (tui::palette::CommandPalette)
       │    ├─ one Command vocabulary: Global(GlobalAction) | Task(TaskCommand) | Entry(EntryCommand)
       │    ├─ the catalog is complete — every command in every view; only the wording moves
       │    ├─ a command whose target is missing raises a task or entry target picker first
       │    └─ every command runs through App::execute_command / execute_global_action
       ├─ Enter on a file opens it in place (open_target spawners) — shell stays up
       └─ quit → the loop just returns (no plan, no wrapper handoff)
```

The task and brain-search views share the pure picker logic (`picker::App` matching /
navigation, rendered via `picker::draw_into`) and the one command palette. The search panel lives in a bordered half of the shell alongside
the live brain panel; opening a file or rescoping a bucket happens in place
and the shell stays up.

## Test module structure

Large test suites keep their shared fixture scope in a parent `tests.rs` or
integration-test entry point, then `include!` cohesive sections from a sibling
`*_sections/` directory. Section filenames name the behavior, subsystem, or
invariant they cover, such as `remote_schema_preflight.rs` or
`receiver_origin_upgrade.rs`; they never encode split order. The
`tests/module_structure.rs` architecture guard checks every tracked Rust file
under `src/` and `tests/` and fails with each offending path if a numbered
`part_<digits>.rs` fragment returns. Its receiver production counter masks Rust
strings, raw strings, character literals, and nested comments before parsing
stacked `cfg` attributes and their field, variant, semicolon, or braced target.
It recursively discovers receiver state, provider-delivery, and composed App
service modules so future files enter the production budget automatically.

## Module ownership boundaries

Large command families are organized as directory modules whose children mirror
their dependency seams. In particular, `sync::command` keeps orchestration in
`command/mod.rs`, while status formatting, direction decisions, conflict
presentation, and file-finding rendering live under `command/reporting/`; the
parent re-exports the stable call paths. The same coordinator-versus-detail
rule applies across the large runtime families:

| Boundary | Coordinator / public seam | Focused implementation modules |
| --- | --- | --- |
| Agent compatibility | `agent/{claude,codex,pi}/probe.rs` | `agent/command_probe.rs` owns shared bounded subprocess execution; each frontend probe owns policy, caching, and characterization |
| Ordinary task commands | `command/tasks.rs` | `tasks/set.rs` owns field mutation; `tasks/browse.rs` owns query resolution and browser launch |
| Live ownership | `ownership/` | Per-boot record, pure decisions, guard, claims, recovery, release and read-only reports; the detailed module map is below. |
| Clearing a stuck session | `command/server/release.rs`, `tui/app_ownership/clear.rs`, `tui/palette/stuck.rs` | Terminal questions and exit codes; the worker that lists and clears off the event loop; the picker. All call `ownership::release` on `Home` |
| Receiver installation | `command/server/receiver/{hooks,setup}.rs` | `hooks/{artifact,json}.rs` own confined artifacts and atomic JSON; `setup/validation.rs` owns pure input validation |
| Workspace startup | `workspace/{bootstrap,initialize}.rs` | `bootstrap/selection.rs` owns selector precedence; `initialize/seed.rs` owns empty-workspace detection and seeding |
| Shared HTTP server | `server/mod.rs` | `server/request.rs` owns request dispatch; `workspace_route/loader.rs` owns verified context loading; `lifecycle/table/mutation.rs` owns lease mutations; `receiver/http/email/fetch.rs` owns Resend retrieval and parsing |
| Durable receiver state | `state/receiver/` | `identity.rs` owns logical conversation identity; `job_state.rs` owns lifecycle transitions; `recovery_policy.rs`, `delivery_policy.rs`, and `fallback.rs` own the clock-injected recovery, provider retry, and frozen-authority fallback decisions; `schema.rs` owns the receiver schema coordinator and the thin `schema/delivery.rs` coordinator delegates v12 contract, repair, legacy-notice, fallback-success, index, cleanup, and downgrade work to focused modules under `schema/delivery/`; `model/delivery/` owns validated immutable envelopes and redacted status; `store/response_intent.rs` freezes semantic notices and acknowledgements; `store/completion/` owns the atomic final-answer transaction; `store/control.rs` owns atomic `/new`, `/restart`, dropped-job notice, and acknowledgement transactions; `store/delivery/{claim,decode,result,status}.rs` own generic exact response claims, typed row decoding, result CAS, and content-free counts; the thin `store/delivery/reconciliation.rs` coordinator delegates semantic repair and retry/requeue work to focused children; `store/answer_cleanup.rs` owns post-answer cleanup; `store/reconciliation.rs` and `store/claim/` own recovery repair and FIFO selection; `store/session.rs` owns exact receiver registration and release |
| Sync engine | `crates/brain-sync` (capture, publish, discover, materialize, runner, scheduler) and `sync/v2/` (Brain's table adapters, runner client, commands) | The engine receives paths and two traits, `Remote` and `TableAdapter`, and never reads Brain's config. `remote/daemon/` isolates the rclone daemon, and `sync/v2/table/owner.rs` holds the task-store lock. The legacy `sync/csv_sync`, `sync/command/reporting.rs` and `sync/run/` remain for protocol 1 only |
| TUI | `tui/runtime/mod.rs` and focused state/coordinator modules | `runtime/builder.rs` owns ordered startup acquisition and application assembly; `runtime/mod.rs` owns process-lifetime execution and resources; `runtime/ownership.rs` registers this TUI in the per-boot record, unwinds failed startup registration, and leaves after session cleanup; `state/tasks.rs` owns task-list view, query, selection, and layout state; `state/shell.rs` owns main-view, focus, search, logs, layout, and active-tab navigation, with `state/shell/tree.rs` holding its brain-directory sub-view surface; `runtime/tick.rs` owns the sole recurring receiver-consumer call; `runtime/shutdown.rs` pins acquisition and teardown state; `runtime/terminal.rs` owns `/dev/tty`, ratatui, and terminal-mode restoration; `receiver/runtime.rs` owns bounded effects for the durably authorized run, never endpoint or queue authority; `app_brain/launch/session.rs` owns Main selection and prompt queueing; `app_manual_session/launch.rs` owns shared Manual launch; `app_actions/triage/decision.rs` owns pure triage decisions; `palette/command/catalog.rs` owns the command catalog |
| Live receiver runtime | `tui/receiver/{planning,runtime,run,session,failure,attachments}.rs` and `tui/app_brain/receiver/` | The runtime retains only one transient agent effect plus bounded cleanup effects, revalidated against the state DB across ticks. `app_brain/receiver/dispatch.rs` advances the generic durable delivery lane before recovery and ordinary dispatch, then performs a reconciliation-only pass afterward. `control.rs` applies durable control transactions without provider calls. `tui/state/services/receiver_delivery.rs` is the sole nonblocking provider executor facade. Provider formatting and credential access remain under `server/`. No process-local inbound queue, endpoint, warm-panel lease, or reply handoff remains. |
| Structured env | `env/vars/mod.rs` | `env/vars/path.rs` owns dotted-path traversal and flattening |

The delivery schema coordinator delegates table contracts, row repair, legacy
notice conversion, acknowledged-fallback restoration, managed indexes, cleanup,
and downgrade to the focused modules under
`state/receiver/schema/delivery/`. Recovery claim discovery shares
reconciliation's exact semantic-response exclusion, so jobs proved to be in the
independent delivery lane do not block later agent recovery work.

BR-17 extends those receiver seams without adding another runtime queue.
`state/receiver/transcript.rs` renders deterministic portable turns, while
`store/completion/` owns the immediate transcript, immutable final-answer
outbox and completion proof, exact binding, answer-ready, and
agent-claim-release transaction. Duplicate validation reads only that immutable
proof, so later conversation turns or binding changes cannot change an earlier
completion's identity.
`tui/app_brain/receiver/artifact/file.rs` owns the finite descriptor-bound
artifact snapshot; `active/terminal.rs` performs exact authorization and answer
commit, then `answer_cleanup.rs` retries the ordered private cleanup effects.
Provider answer delivery is no longer part of terminal App cleanup.
The enabled App tick advances it independently through
`tui/state/services/receiver_delivery.rs`: it applies typed results,
reconciles expired leases, claims the oldest due semantic response, reserves bounded
worker capacity, and distinguishes provider attempts from local construction
failure. A provider attempt commits `provider_io_started` before it publishes
curl work. A local construction failure keeps that boundary at zero and commits
one typed definitely-not-accepted result through a separate exact CAS. Provider
publication is nonblocking; a failed handoff proves the operation never started
and reverses only that exact IO-start CAS and attempt increment.
`server/delivery/{executor,provider_attempt}.rs` keeps provider IO off the event
loop, bounds response capture, and returns content-free result classes.

The durable receiver model is split beneath the thin `model.rs` coordinator:
`model/{identity,conversation,observation,job,claim,effect,work_summary}.rs`
separately own opaque identity, continuity, lifecycle evidence, persisted rows,
claims, typed effects, and the content-free status snapshot. Its store uses one
deferred read transaction and one aggregate query over finite state, count,
attempt, and ordering columns. Delivery aggregation joins through the selected
workspace's jobs, so a foreign row in the same database cannot change that
workspace's status. It never decodes inbound, transcript, answer,
envelope, recipient, provider-body, credential, root, or path data. The schema coordinator delegates schema-v11 notice repair and
downgrade to `schema/notice.rs`, the older adjacent downgrade steps to
`schema/downgrade.rs`, and recovery-specific repair to `schema/recovery.rs`.
Observation persistence computes its progress and immutable absolute deadlines
through the pure lifecycle-deadline helper, so SQLite does not carry a second
clamp decision.

BR-16 Task 4 originally added focused live-receiver seams:
`app_brain/receiver/recovery.rs` executes neutral reconciliation effects;
`recovery_launch/{claim,pre_spawn_cleanup,effects}.rs` separates persisted
recovery selection, retryable pre-spawn cleanup, and post-spawn capability
transfer; `recovery_launch/effects/{activation,cleanup}.rs` separates exact
commit and tab activation from shutdown-first cleanup. BR-17 removes the local
notice handoff: reconciliation converts the legacy bit to one semantic outbox
row, and the generic delivery worker owns it thereafter. The reconciliation
cleanup helper owns the exact
stale-registration PID proof used only after App reconstruction.
`state/services/receiver_cleanup.rs` runs that proof, ownership protection,
artifact removal and acknowledgement on one cancellable worker. The receiver
tick only polls its private result channel. The worker retains the immutable
command context and exact reconciliation effect. It samples the workspace
database change version before the slow proof, then requires the same version
under the acknowledgement transaction before removing files. A concurrent
workspace commit, stale registration, cancellation or file error leaves the
durable cleanup fence for a later attempt. No ownership query runs inside that
workspace transaction. Disabled or shutting-down receivers cancel pending work;
a replacement worker waits for the previous one to settle.
`store/reconciliation/recovery_registration.rs` derives a recovery Resume
cleanup fence only from the exact job, token, conversation, actor, channel,
frontend, instance, native session, present lifecycle source, registration
actual value, and non-null lock. `spawned_cleanup.rs` uses the same proof in
one immediate transaction to return either exact cleanup authority or a
changed durable world after local shutdown.
`active/terminal.rs` applies that same typed transition when a competing
coordinator wins between an active recovery's scan and its renewal or
observation CAS. The reachable controller becomes cleanup-pending authority and
is retained through shutdown, artifact, acknowledgement, and store failures;
only the exact acknowledgement releases its registration and native lock.
Before an accepted observation can become a cleanup fence, reconciliation
classifies its exact session attribution as bound, prior-binding Fresh conflict,
or absent. The bound path writes the lifecycle-native session to the exact fresh
registration in the same transaction that binds the conversation. A Fresh
conflict proves the ordinary job and token, observed instance and native
session, locked Fresh lifecycle row, launch placeholder, prior conversation
binding, and optional registration actual ID without replacing that prior
binding. It terminalizes with an exact cleanup fence for the conflicting run.
Absent or mismatched evidence terminalizes without deriving a cleanup fence
from the observation, so recovery fails closed without persisting a tuple that
cannot be acknowledged. Restart cleanup also recognizes the Fresh-conflict
proof and one narrower pre-acceptance case: an exact failed ordinary fresh
registration whose conversation is still unbound and whose recorded PID is
dead.
The local durable-run handle keeps recovery claims separate from ordinary
continuation. Before spawn, store ambiguity restores the exact recovery claim
only after controller and registration cleanup completes. After successful
spawn, the handle retains the exact controller, job, token, claim owner,
instance, registered and native session attribution, scope, frontend, PID, and
durable-commit status until activation succeeds or shutdown-first exact cleanup
finishes. Commit errors remain ambiguous and are rechecked against the exact
visible launch identity before activation or cleanup is chosen.
Once cleanup begins, local launch-commit memory no longer selects a release
path. A reconciliation effect is authoritative, otherwise the typed spawned
cleanup transition establishes the same exact tuple even after claim expiry.
Pre-spawn cleanup with an attached exact effect uses that acknowledgement too.
Any mismatch or store error retains the local capability, registration, and
native lock. Orderly shutdown establishes restart cleanup evidence but leaves
the exact acknowledgement to a later dead-PID proof.

Session-store persistence is colocated under `state/session_store.rs`, and sync
identity's external command adapter lives under
`sync/identity/remote_command.rs`. Large tests follow the same rule: behavior
groups live in focused child modules but remain descendants of the production
module, preserving access to private implementation details without making a
production file a test-suite container. The line-count audit treats production,
unit tests, integration tests, and fixtures alike.

## Multi-workspace foundation boundary

The foundation separates workspace payload and runtime state along these
boundaries:

| Owner | Location | Examples |
| --- | --- | --- |
| Portable workspace | `<workspace-root>/` | Notes, tasks, `.config/workspace.json`, `.config/users.json`, config, personalization, extensions, and plugins |
| Machine registry | `$XDG_CONFIG_HOME/brain/env.json` (fallback `~/.config/brain/env.json`) | Schema-v2 default plus each canonical record's UUID, root, aliases, local user, receiver switch, and siloed env object |
| Workspace runtime | `~/.cache/brain/workspaces/<workspace-uuid>/` | State DB, TUI/task/user locks, inbox, responses, capability artifacts, migration journal/backups, sync lock/journal/current state/workdir/baselines, `active-logs.json` (live TUI session pointer), and `sync-v2/active-log.json` (live runner pointer) |
| Machine run logs | `~/.cache/brain/logs/` | Active run logs live under `~/.cache/brain/logs/`: every role's timestamped `.log` files (mode `0600` in a mode `0700` directory), daily hook logs, installer logs, and the `.last-cleanup` retention stamp. Machine-wide, never synced. |
| Shared infrastructure | `~/.cache/brain/server/` | Generation-tagged process coordination, an infrastructure-only `server.log`, and `server/active-log.json` (live shared-server pointer), never a default workspace payload path |

Each workspace state DB now contains the durable receiver foundation. An
authenticated `InboundJob` can be inserted with its logical conversation in
one transaction, then claimed in FIFO order with an expiring owner lease
without deleting the row. Explicit state and retry metadata survive database
reopen, and one workspace can have at most one unexpired receiver owner. The
narrow `AppServices` launch surface atomically claims and loads the immutable
job/conversation pair, moves only an exact live launch-eligible owner to
`launching`, and records content-free bounded pre-acceptance retries.
Conversation rows store Brain-owned markdown plus the current
frontend/native-session binding. Native resume is valid only for that same
frontend; another frontend starts fresh from the portable transcript.
Receiver-session registration rows preserve the exact workspace, logical
conversation, actor, channel, frontend, remote instance, registered launch ID,
and lifecycle-reported actual native ID. Fresh runs register an internal
placeholder, while the launch plan supplies a separate UUID to frontends that
accept a native-session ID. SessionStart replaces the placeholder with the
frontend-reported native ID. A resumed run instead registers the conversation's
already-bound native ID, so every frontend may confirm that same ID when the exact durable
conversation binding proves the resume lineage.
Registration and session ownership are created in one transaction, and binding
replacement must match that complete durable tuple. Reconciliation applies the
same rule when an accepted lifecycle session differs from its fresh placeholder:
the registration's actual session and the conversation binding change together,
without overwriting a different established native session.
The durable reconciler inspects the oldest blocking nonterminal row under one
immediate transaction before ordinary work may advance. It compares the full
token, owner, retry, observation, attempt, and deadline snapshot. An unaccepted
timeout becomes a bounded ordinary retry; a first accepted stall becomes one
ownerless due recovery with the exact native binding preserved and an exact
instance/session cleanup fence. The App shuts down that superseded native run,
removes its exact artifacts, and acknowledges the exact fence before a recovery
claim can proceed. Both
targeted and discovery claims also require the recovery to be the workspace's
globally oldest claimable or blocking row. Exhaustion, ownerless recovery or
absolute expiry, missing resume evidence, incomplete legacy completion, and
any claimed-recovery planning, registration, spawn, or shutdown failure become
terminal with an immutable unavailable-notice outbox row. Every terminalized live run
with an exact instance/session pair retains that tuple, registration, and
session lock; recurring
reconciliation redrives the same content-free cleanup identifiers across
restart until an exact failed-state acknowledgement clears them. Store-level
redrive does not itself make the terminal row a FIFO blocker. Local cleanup
after a crashed pre-acceptance ordinary run may use an unbound conversation only
when the exact original fresh registration, current session lock, cleanup tuple,
and dead recorded PID all still agree. Recovery and bound lineages retain the
native-conversation requirement. Cleanup tracks successful shutdown and artifact
removal independently, so a later tick
resumes only the remaining step before FIFO advances. The response remains
`cleanup-gated` until exact cleanup acknowledgement promotes it to `ready`.
An observed ordinary child exit retains a stopped tab and exact local run in
`DurableReceiverRun::Exited` until reconciliation authorizes retry or terminal
cleanup. This local proof allows cleanup acknowledgement while the owning TUI
is still alive; an absent run still requires the existing dead-PID proof.
An ordinary run that loses its claim or polling identity takes a different
path. `active/terminal.rs` marks only the matching admission Closing and
tries interactive shutdown against the tab ID, job and instance. A pending
or failed stop leaves the whole run in `Active` for shutdown retries only.
After confirmed shutdown, the coordinator checks for a cleanup fence that
another reconciler may have written since the tick began. An exact fence
moves the stopped run into `CleanupPending` for artifact removal and
acknowledgement. Without a fence, Brain removes the exact stopped tab,
reconciles the panel and cleans up its instance files.

An uncertain ordinary launch that crossed spawn (for example, post-spawn launch
commit uncertainty or a failed shutdown / cleanup blocker) transfers into
`DurableReceiverRun::LaunchCleanupPending` (`tui/receiver/run.rs`,
`app_brain/receiver/{dispatch,launch_effects,shutdown}.rs`), which fences the
job durably via `Db::fence_uncertain_ordinary_launch` (`state = 'failed'`,
`claim_owner = NULL`, `recovery_cleanup_instance`/`session_id`, and a
`CleanupGated` unavailable-notice while rejecting `FinalAnswer` and `'fork'`
rows) so neither the 120 s launch deadline nor a restart can trigger
`RequeuePreAcceptance` duplicate work. Both `dispatch.rs` and `shutdown.rs`
shut down the controller (revoking its grant) before retrying fencing so a
post-fence hook rotation cannot race; once local shutdown and artifacts are
confirmed, `Db::terminalize_uncertain_receiver_launch` or exact cleanup
acknowledgement releases the registration and promotes the notice. On restart
after a post-fence `P -> N` rotation where fenced placeholder `P` has
`locked_pid IS NULL`, `state/receiver/store/reconciliation/cleanup/rotated_stale.rs`
verifies every non-fork rotated `locked_pid` for the exact scope tuple is dead
before releasing both `P` and `N`, while Branch 2 in `cleanup.rs` excludes both
`'fork'` rows and `recovery-native-session-unavailable` (`fresh_conflict`) so
prior conversation bindings remain isolated.
Provider acknowledgement is independent and cannot invalidate cleanup authority. Controller
cleanup, validation, launch, and notice delivery remain outside the state layer.
The state layer separately leases a pending terminal notice to one finite writer
without reusing claim or cleanup ownership. Every durable receiver boundary
publishes a typed, content-free lifecycle event only after its transaction
commits. Ingress, claim, launch, acceptance, progress, recovery, answer
readiness, cleanup promotion, delivery result, and terminal advancement share
finite event, phase, ordinal, count, and reason fields. The logger cannot accept
actor, workspace, job, prompt, answer, envelope, provider body, credential,
root, or filesystem path fields. These events append to the same machine-wide
infrastructure stream read by `brain server logs`. A transaction that crosses
more than one boundary retains each finite event fact through commit and emits
each record afterward. Summary-derived counts are optional enrichment: when the
post-commit read fails, the core transition is still emitted with an explicit
`unavailable` metric. Delivery lifecycle construction accepts only known
durable delivery and job states; an unknown persisted value is an error rather
than an invented failed transition.
`app_brain/receiver/resume.rs` treats that binding only as a candidate. It asks
the selected `AgentController` to validate the native history, then renews the
exact durable owner before interpreting missing history or a validation error
as a Fresh fallback. A validated candidate is claimed through its exact session
registration and followed by another renewal before a rejected claim may fall
back Fresh. Lost and deferred ownership are separate typed outcomes and can
never become Fresh. `tui::receiver::planning` renders that already-authorized
choice with a UTF-8-safe recovery prompt capped at 36 KiB. The isolated-tab coordinator
uses these operations from the one recurring `App::tick_receiver` call.
`app_brain/receiver/dispatch.rs` owns delivery reconciliation, restart, held-run,
recovery-claim, then ordinary-claim tick order;
`hold.rs` gives a job back to the queue when the server is gone before its agent
starts, and renews the deadlines of one that waits for the ownership record;
`recovery.rs` executes exact local cleanup effects, including the persisted
stale-PID proof required when a restarted App has no local tab;
`recovery_launch.rs` (with `recovery_launch/probing.rs` and `recovery_launch/preparing.rs`) owns accepted-work resume validation, exact session claim,
and launch through the persisted frontend;
`resume.rs` owns resume validation and registration; `launch/mod.rs` owns capability
checks, fresh registration, planning, and launch preparation (with `launch/probing.rs`
and `launch/preparing.rs` owning the asynchronous probe and prepare polls);
`launch_effects.rs` coordinates issued worker results, exact adoption, and
deferred cleanup before background insertion; `agent/controller/issued.rs`
performs final spawn on a shared worker; and
`ownership.rs` owns the semantic fresh-clock exact-owner gates used after slow
effects and before retry mutation. `attachment_dispatch.rs` owns nonblocking
staging-result decisions; `active.rs` owns exact-claim renewal and polling,
while `active/terminal.rs` owns terminal authorization and cleanup;
`artifact.rs` owns content-free exact completion correlation;
and `reply.rs` preserves immutable provider delivery. Fresh and native-resume
prompts for Claude, Codex, and pi are initial launch data for the isolated
controller. No receiver branch can select, borrow, or inject the main panel.

Authenticated provider ingress now uses this foundation as its acceptance
boundary. After final workspace and lease authority revalidation, the shared
server opens the addressed workspace DB with the remaining HTTP handoff budget
and atomically inserts or deduplicates the exact job and conversation. Provider
success follows that transaction, so process or TUI restart cannot erase
accepted work. The shared process still requires a live enabled lease for
routing and remains ingress-only. The live TUI alone claims durable work and
owns agent launch, completion, and delivery.

One bootstrap resolves an immutable `CommandContext` / `WorkspaceContext`.
Env, config, personalization, state, TUI, tasks, reindex, sync, and child
integrations consume that selection or a path derived from it. Ordinary
runtime code does not reopen the registry or resolve a global root. Detached
workspace-owned children carry `--workspace <canonical-name>` plus the selected
UUID in `BRAIN_WORKSPACE_ID`; bootstrap refuses the child if that expected UUID
does not match the selected registry record. Integrations receive
`BRAIN_WORKSPACE_ID`, `BRAIN_WORKSPACE`, `BRAIN_ROOT`, `BRAIN_ACTOR_ID`, and
`BRAIN_CHANNEL`, with agent-session values added separately.

Active run logs live under `~/.cache/brain/logs/` through `src/logging/`.
`WorkspacePaths::logs_dir` is reserved and unused; current diagnostic logs do
not use that UUID-scoped path. Each live session publishes a PID-verified
pointer next to its runtime state (`active-logs.json` for the TUI,
`server/active-log.json` for the shared server, and
`sync-v2/active-log.json` for the sync v2 runner) so `brain logs path` and
the TUI modals resolve the exact open file without guessing from mtimes.

The frontend-neutral `agent` facade, concrete Claude/Codex/pi adapters,
registry-driven construction and lifecycle metadata, PTY transport, main and
triage controller ownership, receiver controller dispatch, advisory portable
access modes, and the pi lifecycle extension are active. Coordinated
task-schema activation is available only through explicit workspace migration.
The shared process control protocol, live TUI leases,
heartbeats, crash recovery, final-TUI shutdown, opaque-ingress routing,
authentication, actor resolution, durable job admission, TUI durable dispatch,
and delivery are active.
`workspace_only` is easy-to-bypass prompt guidance plus capability filtering,
not a security or isolation boundary. It reduces accidents and naive leakage
among trusted users; adversarial or sensitive workloads require an external
OS, VM, machine, or container boundary. Changing the machine default never
changes portable access mode. The controller accepts a workspace-only launch
only when its capability plan has the same access mode and selected workspace
UUID; unrestricted launches carry no plan and do not parse capability
configuration. Those are the only accepted access contexts. Unrestricted with
any plan, workspace-only without a plan, and mismatched workspace-only plans
all fail before frontend or transport work.

## Modules

### Cargo workspace and `crates/brain-sync`
The root `Cargo.toml` is both the `brain` package and a Cargo workspace with
one member, `crates/brain-sync`. Its `default-members` are both crates, so
plain `cargo test` and `cargo clippy` at the root cover the engine too, while
`install.sh` builds only `--bin brain`. Lints live in `[workspace.lints]` so both
crates share `unsafe_code = "forbid"` and the clippy `pedantic` + `nursery`
set. The root manifest is the single version source; the engine crate stays at
`0.0.0` with `publish = false`. `brain-sync` is the offline-first sync engine
that Brain 0.112.0 and later ship. It knows files, tables and a remote object
store, and nothing about tasks, the TUI, workspaces or Brain's configuration types.
`brain` depends on it by path (see "Dependencies") and teaches it Brain's own
stores through `src/sync/v2/` (see "`sync/`"). Only a workspace whose
`sync` block says `"protocol": 2` runs the engine; from 0.112.0 the startup
migration binds every complete legacy block (see "`startup_migration/`"). See
[sync-engine.md](sync-engine.md) for its boundary and test commands.
For diagnostics the engine exposes a zero-dependency `LogSink` callback
(`Arc<dyn Fn(&str) + Send + Sync>`, default no-op) threaded through the
runner, election, transfer, daemon, and lease code; Brain wires it to
`logging::log` in `src/sync/v2/`. The daemon spawn path rotates `rcd.log`
when it exceeds 10 MiB so the `rclone rcd` log cannot grow without bound.

### `main.rs`
The binary entry point is intentionally thin: first check
`ownership::guard::run_if_asked(std::env::args_os())` before command parsing
so `brain __agent-guard` launches never enter clap, logging, startup
migration, or workspace bootstrap (exiting with the agent's status, or `125`
on guard refusal); then parse, context-free help/version
exit, early logging init (`logging::init_with` before
`recover_interrupted_pull` and `startup_migration::run_current()` so neither
runs blind), one workspace bootstrap followed by `logging::bind_workspace`,
one dispatch call, and one top-level error
boundary. `exit_with_error` records the fatal error through
`logging::log_error("fatal exit", error)` before dropping the log guard.
Read-only status probes and `Cmd::Logs` create no run log file; with
`--verbose`, `Cmd::Logs` still mirrors diagnostic lines to stdout through
`logging::set_stdout_enabled`. Short-lived `Cli` runs finish with a capped,
throttled retention check (24-hour interval, at most 50 deletions) so cleanup
stays sub-5ms and never blocks exit. It links the library modules instead of declaring a duplicate module
tree. `command/dispatch/` owns the exhaustive `Cmd` routing and pre-guard escape hatches, while focused
`command/{configuration,tasks,sync,server,workspace,users,reindex}` modules own the
existing handlers. `command/server/` further separates receiver setup, HTTP
server lifecycle, habits dispatch, and machine-wide process cleanup. Receiver command ownership is reflected
on disk: `receiver/mod.rs` owns dispatch, `receiver/setup/` owns selected-record
provider planning plus portable-user mapping, `receiver/url.rs` owns the webhook
URLs, `receiver/identity.rs` owns the configured per-channel address behind
`receiver email` / `receiver phone`, and `receiver/details.rs` owns the bare
`brain receiver` listing. Its `details/work.rs` child owns the shared redacted
durable-work formatter used by the listing, `receiver status`, and the TUI
receiver-status action, including the same answer-ready, delivery-phase, and
terminal-reason labels. The listing builds a read-only context per registered
record through `workspace::peer_context`, the same helper `workspace list` uses,
so one unreadable peer degrades to a themed note instead of failing the run. Its `setup/transaction.rs` owns
bounded rollback orchestration across the selected machine record, portable
users, and hook artifacts; `setup/transaction/{lock,snapshot}.rs` own the
advisory lock and exact filesystem restoration mechanics. One workspace-local advisory lock spans snapshot, every write,
commit, and rollback, so concurrent setup attempts cannot claim or restore one
another's identical after-images. `receiver/hooks.rs` owns
registry-driven frontend lifecycle installation;
its focused installer tests live in the owned `receiver/hooks/tests.rs`
submodule.

### `startup_migration/`

`startup_migration/mod.rs` owns a small ordered table of version boundaries,
and `startup_migration/runner/` owns step execution, deferred settlement, and the version stamp.

Migration 23, `live_ownership.rs`, introduces epoch 5 at 0.125.0. The installer
defers across older live TUIs or servers and the direct installer handoff
refuses an incompatible process. The registry stays at schema 5, so the runner
checks every ready root and managed hook before even the older lifecycle
writers run. `prompt_free/transition/atomic.rs` compares target bytes and modes
for each script and the rendered Claude and Codex settings. Every ready
workspace gets this check even when all four scripts already match.
`ready_roots.rs` decides which roots may be written before any write. A root
that is a symlink or belongs to another user is refused if one of the steps
would write to it: the managed scripts and settings, the settings' lock files,
the older script names in `.claude/brain-hooks/` or `capture/`. Such a root that
needs nothing does not stop the repair of another. A registry upgrade refuses it
in any case. Leftover OpenCode files stay in it, and a workspace waiting for its
first sync gets no `capture/` through a symlink. Bundled skills are outside this
check. Their refresh runs after the migrations and refuses a symlinked root
itself when skills are due, with `refresh_failed [prepare_package]`.
`destination.rs` checks search and creation rights in the nearest existing
directory for each replacement. On macOS it asks the kernel about existing
targets and distinguishes creating a file from creating a subdirectory.
`destination/inheritance.rs` reads the directory ACL with `/bin/ls` and
checks relevant principals with `/usr/bin/dsmemberutil`. It follows each
rule through the missing directories to the final file, respecting the
inheritance limit. Directory rights such as `list` and `add_file` become
`read` and `write` on files. Each operation checks its own ordered grants
and denials, including both rights needed for a metadata lookup. A temporary
file can grant deletion itself. The original target still needs independent
authorization and file flags still apply. No probe is created. Matching bytes
and mode skip the write checks, even for an immutable file.

The ownership step tries to create a record when it proves both directories
absent. It can also resume a failed first open with this boot's explicit
unfinished note and a missing or empty private database without a journal.
`Record::resume_creation` rechecks those conditions under the witness lock.
On macOS the checks cover reopening the note, new lock and database, and
removing temporary files and the rollback journal. Patch upgrades reconcile
the record and hooks on their first command. A TUI still opens and validates
this boot's exact record before acquiring a server lease. A command that
launches no agent can continue after a record failure.

Both direct and staged downgrades refuse a pending migration under the
exclusive invocation lock. Brain checks legacy process evidence and probes
live locks through read-only descriptors. Inaccessible lock evidence blocks
the transition. Brain verifies all target roots before recovery. A downgrade
past 0.124.0 also checks the older OpenCode restore at this point.
Under the invocation lock, explicit handoffs check that the version stamp
can be replaced before any migration runs. An exact private stamp needs no
write. Ordinary startup still logs a failed stamp and repeats reconciliation
on the next invocation.

Brain takes an existing witness lock before reading the record. It validates
claims and the full chain from each claim to its launch and TUI, even if the
database lost a foreign-key declaration. Before recovery, `destination.rs`
checks the witness replacement and removal of both ownership trees,
including earlier boots and guard files. An empty record needs no writes.
For a nonempty record, Brain also checks the rollback journal.

The migration checks each launch in the validated snapshot. Only an ended
TUI with an identified running agent needs a stop request. Brain verifies
an existing request or checks that it can create a new one, the guard can
inspect its metadata, and recovery can remove it. No probe file is created.

Brain then reopens the original database against the same witness. It
verifies that the recovery connection is writable and can start an exclusive
transaction. It rolls back immediately, confirms autocommit and rechecks
the database ID, witness and original file before the sweep. No transaction
spans a process probe or a guard wait. Another connection can still take a
lock after this check.

`sweep_snapshot` receives a separate `Reach` for each launch and repeats
the evidence checks before any stop. A guard first identified during that
sweep cannot receive an unchecked request.

A missing witness lock is created only after recovery succeeds.
Brain rechecks the destinations and record after
acquiring it. The witness lock spans the final identity check and hook restore.
Only the launch guard may signal a leftover agent. After recovery the original
record must still be current and contain no TUI or launch. The migration
restores the frozen 0.124.0 hooks, marks removal resumable, then removes the
record directory followed by the note directory. Older reverse steps run next.

`workspace/setup.rs` owns the four explicit preparatory routes: Repair,
Create, Attach and Migrate. The first three reuse registry-only preflight and
transactions; Migrate reuses migration-only bootstrap and the complete rollout
coordinator. An invocation-owned `startup_migration/setup.rs` callback is
consumed once just before managed-skill compatibility, or after a successful
traversal that omitted that entry. Earlier migration failure leaves it
unconsumed. Setup and compatibility must both succeed before the machine stamp
advances or the deferred setup result is printed; a later failure reports
committed local work and exits without redispatch or rollback.

Each migration supplies `up` and `down`; `version.rs` provides the three-part
semantic comparison, and a focused module such as `lifecycle.rs` owns the
actual cleanup, transformation, and target-state reconciliation. Ordinary
commands run toward the compiled version and then reconcile its migrations so
missing managed files self-heal. The lifecycle migration also retains inert
workspace-local forwarding shims for hook commands cached by agent processes
that started before the migration; no current frontend setting registers those
legacy paths. The 0.81 receiver-lifecycle migration installs the normalized
observation producers and has an exact down path that removes only its canonical
hooks and script while restoring the frozen 0.80 OpenCode plugin. Same-basename
user commands are not managed entries. The 0.84.8 receiver-cleanup migration
reconciles the exact cleanup fence on upgrade. A one-sided fence is rebuilt only
when one registration plus its attributed session row matches the durable
conversation's frontend, user, channel, and native session as well as the job's
workspace, conversation, channel, and known cleanup half. Ambiguous or
mismatched evidence terminalizes the job and clears the invalid fence without
releasing any unproved registration or session lock. Exact acknowledgement
repeats the same conversation/job attribution proof before releasing a complete
tuple. Its down path terminalizes any
cleanup-pending recovery without clearing the retained instance/session tuple,
registration, or native-session lock, so a 0.84.7 binary cannot replay it and a
later upgrade can finish exact cleanup. The 0.84.12 receiver-notice migration
adds the dedicated finite writer owner and expiry columns as schema v11,
repairs a one-sided lease by clearing it, and has an exact down path that
removes only those two columns before the recovery downgrade chain continues.
The 0.85.0 receiver-delivery migration adds schema v12 and its dedicated
`receiver_deliveries` outbox plus the content-free
`receiver_answer_cleanups` capability. Upgrade and same-version reconciliation
repair partial delivery leases conservatively, add optional delivery and
controller-shutdown acknowledgement fields before rebuilding indexes, and add
the nullable job response-sender column without changing the older inbound JSON
shape. New authenticated ingress fills that column; legacy NULL rows fail
terminally instead of consulting mutable configuration. Repair fingerprints
the normalized canonical SQL for both complete v12 table contracts and rebuilds
a table when any state, lease, provider-IO, foreign-key, uniqueness, or other
invariant differs. It also verifies managed indexes and fails closed when
duplicate semantic rows prevent safe uniqueness repair. Blank acknowledged
provider references become explicit ambiguity. Before claim or reconciliation
decoding, a raw-value pass repairs every malformed delivery identity, state,
and unsigned-time shape. Exact corrupt rows receive a deterministic replacement
identity and terminal `invalid-request` outcome; unrecoverable orphan rows are
removed and matching job authority is terminalized when it can be identified.
Malformed active semantic-response envelopes, including envelopes written before
the outbound sender was frozen, are preserved but terminalized together with
their matching job so they cannot re-enter agent execution or block a later
valid response. Missing outbox rows or tables terminalize every delivery-lane
job kind during same-version repair and downgrade. Repair also adds the frozen
fallback authority and explicit terminal-decision columns, defaults old terminal
rows to `no-safe-fallback`, and retains valid generic response rows. Downgrade first validates every
required v11 conversation, job, recovery, notice, and registration column under
an immediate writer. It then refuses any cleanup without durable confirmed-exit
handoff, validates every exact unreleased registration/session, removes only
the named response, observation, and observation-lock files, and releases the
exact registrations and locks. Runtime and downgrade cleanup open every cache
ancestor and target without following symlinks, verify the target identity, and
unlink relative to the held parent descriptor. Artifact failure rolls back database changes so
the automatic installer downgrade can retry without losing cleanup authority.
An acknowledged fallback plus its same-job terminal source with a durable
`fallback-planned` decision restores the job to done during repair and downgrade;
that stored relation, rather than row ordering, prevents a successful fallback
from being demoted or resent. Only after that drain does downgrade map other
nonblank provider acknowledgements to done and every other delivery to a
non-replayable terminal job, preserves conversation
transcripts, and only then removes the cleanup table and outbox. It rebuilds
`receiver_jobs` from the canonical v11 DDL inside the same transaction, copying
only retained v11 columns and recreating its checks, uniqueness, foreign key,
and managed indexes before recording version 11. Rows that cannot satisfy that
contract abort without stamping or dropping the v12 database state.
The 0.86.0 receiver-notice cutover advances state to schema v13. Recovery
terminalization now inserts the immutable unavailable response in its source
transaction, using `cleanup-gated` only while an exact cleanup tuple remains.
The exact cleanup acknowledgement promotes that row to `ready`. Upgrade maps
v12 pending rows by the same rule and rebuilds `receiver_jobs` without the
pending bit or its writer lease. An interrupted upgrade accepts an existing row
only when its typed immutable envelope and state exactly equal the deterministic
render; decode failures and valid-but-different envelopes roll back with the
legacy authority intact. Downgrade takes an immediate writer before
schema inspection, reconstructs exact v12 pending state for gated rows, retains
representable outbox rows, and rebuilds both table contracts atomically.
The 0.87.0 manual-session migration installs schema v14 in existing registered
workspace databases. Same-version reconciliation restores a missing mapping
table or managed index without synthesizing a Main row. Its down operation
drops only the manual mappings and records v13 before the existing receiver
downgrade chain runs; native-session history and receiver data remain intact.
`startup_migration/manual_session.rs` registers both operations in the same
version-directed dispatcher used by the installer.
The 0.94.0 capture migration (`startup_migration/capture_directory.rs`) is the
only one that touches workspace *content* rather than machine state: it creates
the `capture/` in-basket in every registered workspace root that exists, so an
upgrade provisions all of a machine's workspaces instead of whichever one is
selected next. It skips a root this machine does not have, since creating a
directory there would invent the empty workspace root resolution refuses to
invent. Its down operation removes the in-basket only when it is empty; an
older binary ignores a directory it does not know about, which beats deleting
the user’s captured material to make a rollback tidy.
The 0.112.0 sync engine migration (`startup_migration/sync_engine.rs`, plan
unit M6.1, design 5) binds workspaces to the new sync engine. Its `up` runs on
every invocation, offline: it reads the registry without the lock and takes
the registry transaction only when a block changes, applying
`sync::v2::binding::bind_ready` to every record. An absent, damaged or
older-schema registry is skipped, so a later invocation binds after
bootstrap upgrades it. `SYNC_ENGINE_VERSION` (`"0.112.0"`) is the version the
next unit's genesis raises the legacy remote manifest's minimum to. Its `down`
stops every bound workspace's runner first, then returns the workspaces one
at a time (`return_one`): each is read and then written before the next is
read. For one workspace it reads the saved manifest (`sync_engine/restore/`),
the store's `legacy-manifest.json` or else the copy kept at
`<sync-v2>/legacy-manifest.json`, and the legacy root's
`.config/workspace.json`, before it writes anything of that workspace. The
pure `restore/decide.rs` then decides (M7.6 B3): a manifest absent, blank or
below `SYNC_ENGINE_VERSION` is never written; one with no readable minimum
Brain version is refused, with or without a saved copy, and the refusal says
to copy `<v2_path>/legacy-manifest.json` over `.config/workspace.json`; one
at exactly that version gets the saved copy's minimum back with its other
fields kept, unless the saved copy is itself raised (refused as corrupt) or
the result is not a valid manifest of the workspace (refused, nothing
written); one above it with a saved copy is refused; with no saved copy a
raised one is refused unless the bucket holds nothing but `.config/` and the
store. Absence is concluded only from a listing that succeeded. A read
failure, a saved copy that is invalid or names another workspace, and a
bound block without a bucket or credentials (a disabled one with them is
restored like any other) leave that workspace bound with nothing of it
changed. Otherwise the workspace gets its manifest written (`rclone copyto
--ignore-times` and a read-back) and its own registry transaction removing
`protocol` and `v2_path`. A workspace that fails stays bound while the
others go on, and the downgrade then fails, naming each one that stays and
the ones already returned. The store's exclude and the local `sync-v2` state
stay.
`run_installer` and the skills refresh route first stop the runner of every
registered workspace that has a `sync-v2` state directory
(`sync::v2::client::stop_all_at`), then acquire the installer fence:
forward upgrades and fresh installs take an exclusive lock on the short-lived
`~/.cache/brain/startup.lock` (bounded 5-second wait so brief CLI startups
finish cleanly), while downgrades also require an exclusive lock on the legacy
`~/.cache/brain/invocations.lock` and full process quiescence (`quiescence::check`).
Long-lived TUIs and the shared HTTP server hold shared `startup.lock` only
during startup and migration settlement; before entering steady state they
register a kernel-locked record under `~/.cache/brain/live/` (`LiveGuard`,
carrying PID, version, and `RUNTIME_COMPAT_EPOCH`) and drop `startup.lock`.
`compat::decide_install_plan` compares the target binary's `RUNTIME_COMPAT_EPOCH`
against every live record (with an explicit contract guard test pinning all
shared protocol and schema versions). Same-epoch upgrades apply migrations,
refresh workspace skills, publish the new binary, and atomically write
`~/.cache/brain/installed-version.json` without disturbing running TUIs or
servers. Breaking-epoch upgrades auto-stop an idle background-only server
(`live_leases == 0`) if no incompatible TUI is open; if an incompatible TUI is
open, they publish the binary and defer migrations in
`~/.cache/brain/migrations/pending.json` (preserving the earliest unmigrated
`from_version` across chained upgrades). Ordinary commands settle `pending.json`
automatically once incompatible processes exit, or fail fast with exit code `75`
(`EX_TEMPFAIL`) while `--help`, `--version`, `brain server status`, and
`brain killall` stay available as pre-guard escape hatches. Running TUIs poll
`installed-version.json` and `pending.json` on the existing 5-second tick via
`tui/update_notice.rs`, render a 1-line bottom update strip, and let the
**Restart brain** palette command return `TuiExit::Restart` so `main` drops
runtime/log guards and `exec`s the installed binary in place.
The version stamp lives at
`$XDG_CONFIG_HOME/brain/migrations/version` (falling back to
`~/.config/brain/migrations/version`). Help and version exit before this module.

`install.sh` compares the installed and built versions. An upgrade installs the
new binary and asks it to migrate forward; a downgrade asks the still-installed
newer binary to migrate backward before replacement. `--name` selects the exact
installed filename used by both version detection and migration dispatch;
the compiled release artifact remains `target/release/brain`. Replacement uses
a private stage in `BIN_DIR` and an atomic rename of the preflighted candidate.
The hidden migration and target-refresh routes exist only for that installer
handoff and exit before ordinary bootstrap. See the installer transition below.

### `cli/`
The clap derive surface, split by command family. `mod.rs` keeps the parser
entry, public re-exports, and the small top-level `Cmd`; `global`,
`configuration`, `tasks`, `sync`, `server`, `workspace`, and `users` own their focused
arguments. All former `crate::cli::*` type paths remain stable. `Cli` owns the
global flags, including raw `--workspace/-w <workspace>` selection, plus one
optional `Cmd`. The shared real/test parser normalization extracts that selector
before Clap's delegated `tasks` tail can capture it, including after a task
positional; `--` stops extraction. Clap retains the exact raw selector, and
registry-aware dispatch resolves it case-insensitively as a canonical name or
alias. Bare `brain` remains equivalent to `brain tasks`.

### `logging/` and `clipboard.rs`
Per-run logging lives in `src/logging/`; the former single `logging.rs` file
no longer exists. `mod` owns the public API (`init`, `init_with`,
`bind_workspace`, `log`, `log_error`, `log_receiver_lifecycle`, `path`,
`session_files`, `register_related_file`, `mark_related_file_ended`,
`set_stdout_enabled`, `redact_argv`, `Guard`) and the chained panic hook.
`naming` owns `ProcessRole` (`tui`, `server`, `runner`, `cli`, `migration`,
`hook`, `install`, `unknown`), workspace slug sanitization (lowercase ASCII
`[a-z0-9-]`, at most 48 chars, fallback `global`), the filename builder and
pure parser, the daily hook log path builder, and the logs-dir resolver
(`~/.cache/brain/logs/`, with a temp fallback only when `HOME` is unset).
`writer` owns `Logger`: mode `0700` directory and mode `0600` `create_new`
open with collision retries (`__r001` through `__r999`), 10 MiB rotation,
the atomic `bind_workspace` rename, the `SessionLogFile` history, write-error
recovery with a dropped-line counter, and mutex poison recovery; segment
opening, rotation, and the rename live in `writer/rotation.rs`. Only the
owning process's active segment is `is_current`: companion files register
with `is_current` cleared. `index`
owns the scanner over the logs directory, the `LogFileEntry` model,
multi-word search and filtering, and the PID-verified
`active-logs.json` / `server/active-log.json` / `sync-v2/active-log.json`
readers and writers, plus `collect_live_active_paths`, the machine-wide
PID-verified live-path set every retention sweep protects. `retention` owns the non-blocking sweep (10 days,
500 MiB total cap, 6-hour `.last-cleanup` stamp, symlink-safe regular-file-only
deletion, active-file protection) and the `server.log` size-rotation archive
helper. `error_fmt` owns the single-line full cause-chain formatter
(`format_error_chain`) and the central `redact_argv`. `export` owns the
bounded 2,000-line / 256 KiB recent-log exporter, and `receiver_lifecycle`
owns the content-free `ReceiverLifecycleEvent` types; both keep their prior
contracts.

Every ordinary run starts with early logging init: `main.rs` classifies the
`ProcessRole` and a tentative workspace slug from `Cli`, then calls
`logging::init_with` before `recover_interrupted_pull()` and
`startup_migration::run_current()`. After bootstrap succeeds,
`logging::bind_workspace(canonical_name, Some(uuid))` atomically renames the
open file onto the canonical workspace slug when it changed (for example
`global` or an alias onto the canonical name), updating the in-memory
`SessionLogFile` path while keeping one inode per run; on rename failure it
keeps writing to the original descriptor and logs the failure. Filenames are
`<YYYY-MM-DD>T<HH-MM-SS>__<role>__<workspace>__p<pid>[__r<part>].log`. When
the active segment reaches 10 MiB, the writer closes it, stamps its
`ended_at`, opens the next `__r<part>` segment starting at `r002`, and fires
the optional session-change callback that the TUI, server, and runner use to
refresh their sidecar pointers. `init_with` also installs a chained panic
hook that logs panic location and payload without panicking recursively, and
`exit_with_error` records the fatal error before dropping the guard, so
background-thread panics and fatal exits are never silent.

A running session tracks `Vec<SessionLogFile>`: its own segments plus any
related server, runner, detached sync child, and daily hook files registered
through `register_related_file` (with `mark_related_file_ended` on restart).
The TUI mirrors that list to `~/.cache/brain/workspaces/<uuid>/active-logs.json`,
the shared server publishes `~/.cache/brain/server/active-log.json`, and the
sync v2 runner publishes `~/.cache/brain/workspaces/<uuid>/sync-v2/active-log.json`
(all mode `0600`, atomically replaced, removed on clean shutdown;
`process.json` is untouched). `brain logs path` and the TUI modals trust a
pointer only after verifying its PID is live.

Retention never blocks the TUI, server, or CLI. Long-lived processes (TUI
startup plus a 6-hour tick, shared server startup plus a 6-hour loop, sync v2
runner startup plus a 6-hour loop) spawn a detached `brain-log-cleanup`
thread throttled by the `.last-cleanup` stamp; short-lived non-read-only CLI
commands check only when the stamp is over 24 hours stale and cap deletions
at 50 files. The sweep deletes finished `.log` files older than 10 days and
enforces the 500 MiB cap oldest-first, and the shared server rotates an
oversized `server.log` (over 10 MiB) under lock into the logs directory on
the same cadence so it ages out under the same rule. Lifecycle hooks append
to one daily file (`<YYYY-MM-DD>T00-00-00__hook__<workspace>__daily.log`) in
the same directory. `WorkspacePaths::logs_dir` is reserved and unused and is
not the destination for any current log.

`--verbose` mirrors log lines to stdout for non-TUI commands and prints the
final log path at process exit. Before the persistent shell takes over
`/dev/tty`, `main.rs` disables the stdout mirror; the TUI keeps the log path
in `App` and offers receiver and brain log actions in the command palette
that switch the main panel to a log view. Command handlers and thin IO
shells call `logging::log` at phase boundaries: dispatch, config/env/persona
actions, task CSV loads and writes, sync/rclone work, server lifecycle
probes, doctor checks, and skill installation. `main.rs` passes argv through
the pure central redactor (`logging::error_fmt::redact_argv`) before either
file logging or verbose mirroring, so receiver provider credentials and
portable phone/email values never cross the log boundary, and the session ID of
`brain server release` is cut to 8 characters. Env assignment
redaction delegates to the authoritative env sensitivity classifier,
including whole `agent_capabilities` values and nested MCP credential
fields, after the same case-and-dash canonicalization as the env command.

`src/clipboard.rs` owns the environment-aware clipboard used by log export,
log-path copy, and file-path copy. A pure classifier
(`select_clipboard_backend`) reads `ClipboardEnv` (`SSH_CONNECTION`,
`SSH_TTY`, `TMUX`, `TERM`, `WAYLAND_DISPLAY`, `DISPLAY`, OS) plus probed
tmux options (`allow-passthrough`, `set-clipboard`) and picks `pbcopy` on
local macOS, `wl-copy` / `xclip` / `xsel` on local Linux, or OSC 52 over
`/dev/tty` for SSH and tmux sessions (direct, tmux DCS passthrough, or tmux
clipboard, with an honest unavailable result when tmux disables both or
`TERM` is `dumb`). OSC 52 payloads are capped at 74,000 raw bytes; an
oversized recent-logs excerpt over SSH or tmux fails honestly and points at
`Copy current log path` or `Open brain logs as text file` instead.
`open_target` keeps compatible `copy_to_clipboard` and
`copy_text_to_clipboard` wrappers that delegate to this module.

### `paths.rs`
Legacy single-root resolution only. `brain_root()` / `brain_root_path()` retain
the pre-migration flat-root, read-only pointer, and `~/brain` fallback boundary
needed to construct the first registry record. Ordinary commands do not use
them to select a workspace; bootstrap supplies an immutable
`WorkspaceContext::root()`. The IO-free compatibility pieces
(`parse_brain_root_file`, `expand_tilde_with_home`) remain unit-testable without
a real `$HOME` or pointer file. See [config.md](config.md).

### `workspace/`
The typed, selection-independent workspace foundation. `id` owns the immutable
UUID newtype, `name` validates canonical lower-case slugs, `context` owns an
already-resolved root and the machine's local user ID, and `paths` derives every
machine-local runtime path from the immutable UUID. `registry/` owns the
versioned machine registry, split by responsibility into `model` (schema and
validated mutations), `validate` (pure whole-registry invariants), `select`
(borrowed canonical/default/alias resolution), `store` (the fixed registry
path, lock-owning transactions, and same-directory atomic replacement), `lock`
(the bounded SQLite transaction lock on the stable adjacent database),
and `migrate` (the one-time flat-env conversion and exact-byte backup).
`bootstrap_policy` classifies every invocation before workspace IO, while
`bootstrap` executes that policy. `read_only` owns the selected-workspace
status path and uses non-recovering readers so observation cannot create a
lock, config value, state DB, or skill render. Context-free and hidden internal-server
routes cannot prompt. Create, attach, remove, and repair first run the
`command::preflight` prompt-and-validation stage; only a complete request may
trigger legacy migration and receive a registry capability. Ordinary commands
inspect the fixed registry path and enter legacy migration only when it is not
already at the current schema; a valid registry avoids all legacy root/config lookup.
They then require a ready selected workspace. `readiness` is
the pure manifest/portable-membership/local-user decision,
`manifest` owns strict portable identity parsing, and successful bootstrap
returns one immutable `CommandContext` containing an `Arc<WorkspaceContext>`,
the request's resolved local `ActorContext`, and the registry store. Interactive repair uses injected `BufRead`/`Write`,
persists under the registry transaction, reloads, and continues the originally
requested command. Root-local stores take the context, machine-env writes also
take its exact `RegistryStore`, and the TUI retains the same `Arc` for watcher,
receiver, session, rendering, state, response, and sync paths. Brain-owned
children receive the typed workspace/actor integration environment.
Detached workspace-owned sync children additionally carry
`--workspace <canonical-name>` and an expected `BRAIN_WORKSPACE_ID` that bootstrap
checks against the selected registry UUID. The detached shared-server child is the deliberate
exception: it owns only machine-shared lifecycle/control state and resolves
request payloads by workspace UUID, so it has no selected `--workspace` argument.

`requirements/` is the centralized, read-only selected-workspace health
inspector. It keeps required availability (root, compatible manifest, portable
users, and local user selection) separate from optional feature health
(`off`, `ready`, or `incomplete`). Its focused inspectors cover sync, receiver
channels, access/capabilities, triage, PDF conversion, Linear, personalization,
and browser/web views; rendering exposes prompt secrecy and exact repair syntax
without stored values. Startup reuses only its required-field decision, so this
model does not replace or broaden the readiness state machine. Workspace list,
sync status, receiver status, and tasks doctor call it with the already-pinned
`CommandContext`; none consults a peer workspace or repairs state while
observing it.

`instructions/` owns the pure generated workspace document model. `document`
produces full before/after replacement plans and verifies receipt revision 3's
whole-frame shape and body digest. Historical planning and `legacy` matching
remain only to validate old transactions and support explicit downgrades. `render`
combines the authored contract with central response policy. `templates` uses the
planner at its missing-document seed seam; package coordination owns subsequent
replacement and checked extension rendering. Direct inline customization is not
an input to the current planner.

The existing mandatory package up/down coordinator applies this 0.106.18 patch
on every registered workspace; no standalone user-run migration is introduced.
Old instruction receipts cannot satisfy current package completeness. Rollback
before-images remain machine-local, not portable active instructions.

### `actor/`

The immutable effective person for one request lineage. `resolve` uses the
machine's portable local user for interactive work, or an enabled normalized
phone/email identity after provider authentication. `context` carries the
validated person ID, display name, and initiating channel through queueing,
session lookup, hooks, task-agent prompts, completion, and response delivery.
When readiness admits a legacy workspace with no portable user file,
`local_actor` uses its exact lower-case kebab legacy local ID as an interactive
compatibility actor and writes nothing; readiness never activates portable
migration. Readiness rejects every nonblank ID that the `UserId` parser would
reject, so actor bootstrap cannot discover a weaker legacy acceptance rule.

### `response_policy/`

Pure channel presentation selected from `actor::Channel`. `mod.rs` owns the
structured `ResponsePolicy` and SMS character limit; `render.rs` selects authored
templates from `templates/workspace/response/` for launch instructions and the
all-channel workspace reference. Deterministic Markdown stripping and safe HTML
remain in `server/reply/`; delivery freezes both email alternatives in the
existing typed receiver envelope without changing routing or retries.

### `agent/`

`instructions` owns the pure composition of workspace guidance and trusted
actor/channel/access policy. The controller loads the reconciled workspace
`AGENTS.md` before frontend side effects and attaches this separate payload to
`LaunchRequest`. All adapters deliver it explicitly, including unrestricted and
resumed launches. Claude composes configured append text and disables prompt
snapshots; Codex preserves its natively resolved developer instructions through
bounded integration-suppressed probes. `frontend` reserves instruction overhead
within the shell-command budget used by receiver planning.

The frontend-neutral agent boundary. `controller` owns the semantic
`AgentController` facade and the transport trait, so callers can type, submit,
queue, start sessions, launch, inspect completion and session eligibility, snapshot,
observe bounded receiver lifecycle facts, and shut down without constructing
frontend keystrokes. `observation` owns the opaque cursor and neutral
phase/boundary/progress-pulse/request/result/error model, exact current-session ownership gates,
and the shared descriptor-bound schema-v1 snapshot validator. The controller
validates the trusted token, instance, canonical path, lifecycle session, actor,
workspace, channel, and selected frontend before delegation, then reopens
durable state and proves the same ownership again after the read. On Unix the
reader opens the cache path component by component without following symlinks,
validates the opened regular file before and after one bounded read, and parses
only those handle-bound bytes. Receiver coordination therefore never parses
provider transcripts, rollouts, event names, or snapshot grammar.
`BrainPanelState` provides the smallest exact-tab observation facade, while
`AppServices` loads durable cursor facts and applies one atomic receiver
observation batch, including a pulse that carries no new lifecycle phase. The
raw producer revision stays private to the opaque cursor and the state model's
agent-to-state conversion seam; receiver coordination cannot extract or name
it. The single-observation state API exposes only accepted and
progressing phases through `ReceiverNonterminalObservationPhase`; terminal
evidence can reach persistence only through the registration-aware batch
transaction. The active coordinator resolves the current lifecycle
session before crossing that facade and samples a fresh authorization time only
after evidence validation. A terminal lifecycle batch persists that exact
native session as the conversation binding in the same transaction that marks
the job done and clears the claim, so a binding failure rolls back the entire
completion. Local cleanup is deliberately outside that transaction and removes
only the completed or abandoned instance's response, snapshot, and sibling
lock. `frontend` defines the
crate-private frontend trait and adapter operation enum plus complete launch
request and launch spec types. Concrete Claude, Codex, and pi adapters
are also crate-private; callers and black-box tests construct a controller and
cross only the facade. Public launch-spec and input-sequence values are the
transport DTOs needed by external `AgentTransport` implementations, while
their adapter-side constructors remain internal. `input`,
`session`, and `hooks` own the shared input, validated session-plan, completion,
and hook metadata values. `session` owns the canonical `AgentKind` identity,
frontend-neutral `SessionStore`, immutable `SessionScope`, and durable
`CompletionStatus`;
the crate-level `session.rs` re-exports it and keeps adapter-backed command/env
wrappers for compatibility callers and pure tests. `claude`, `codex`,
and `pi` own launch syntax, input sequences, completion, resume evidence, and
lifecycle rules. `retired` holds what Brain still says about OpenCode, which
0.124.0 removed: the refusal wording and the recognizer for its old names. `direct_command` (split into `options.rs` for per-frontend option grammars, arity,
ownership, and conflict checks and `prefix.rs` — with `prefix/forwarder/platform.rs`
resolving Codex Node package native vendor binaries and failing closed when a
recognized package has no resolvable vendor binary — for allowlisted non-authority prefix
assignments, wrapper screening, and static single-`exec` shell-forwarder resolution)
is the single parser behind `parse_launch`, the compatibility builder
`session::build_llm_command`, and every "is this configured command a plain invocation
of the frontend's own executable, with none of the flags Brain appends" question, so
Claude's MCP evidence and pi's skill evidence cannot drift apart. `registry` (including
`registry/compatibility.rs` for shared `LaunchMode`-aware readiness) is the
exhaustive table of frontend constructors, command metadata, command grammars, lifecycle
installations, exact health
checks, capability evidence, and compatibility probes. Shared command, doctor,
setup, and `controller/compatibility.rs` code consume that table instead of switching on
concrete frontends, so `doctor`, `ensure_available*`, `resume_candidate_exists*`,
`can_resume_response_session`, and `Preparation::begin` enforce the same effective
readiness.
`controller/ownership.rs` connects optional machine-wide ownership to the
controller. `Preparation::begin` claims the known conversation after creating
its private bundle and before any transport spawn; it requires the request's
`SessionRole` and title when ownership is enabled. The registry's
`accepts_session_id` fact permits fresh Claude/pi claims; fresh Codex and
receiver launches wait for their real native ID from the start hook. Resumed
IDs are claimed for every frontend. `preparation/spawn.rs` commits `Spawning`
with its complete row snapshot in one transaction, creates the guard lock,
and passes the guard in `LaunchSpec` before issuing the grant or spawning.
An opt-in socket gate in `controller/ownership.rs` can pause only that recorded
start for crash tests, with a five-second connection and IO deadline. The
socket stays nonblocking and every retry checks that same deadline. The gate
has no effect without `BRAIN_TEST_SPAWN_GATE` and leaves the final ownership
barrier in place.
After grant publication and any wait, the final barrier rechecks
the original record and captured launch before calling the transport. Refusal
revokes that launch's grant without touching an existing child. The recorded PID is the guard's process-group leader PID;
start-time observation stays asynchronous. An unused prepared launch enqueues
its exact claim for checked worker cleanup; final ordered draining retries
retained custody if the record is busy. The lease retains the committed
snapshot before post-commit
file checks; a lost or unreadable record refuses spawn and preserves queued
cleanup until the exact original is usable again. Claiming, upkeep, waiting shutdown
(including already quiescent controllers), and leaving retry this custody.
Production TUI controllers receive ownership at startup. Neutral test
controllers may omit it.

`controller/stop.rs` stops a launch in a fixed order: revoke the grant, mark the
record, stop the agent, revoke again and remove the bundle, then confirm the
exit. `StopState` records whether the agent is already gone, so a retry resumes
there. `shutdown_interactive` never waits for the grant's lock or the record;
`shutdown` waits for both. The receiver's `fence_launch_cleanup` reads
`grant_lock_was_busy` so that a fence never runs while the grant's lock was held
busy. After any other revocation error the launch can still be fenced.

For Main and Additional tabs, `app_manual_session/issued.rs` checks the pending
key, generation, and admitted tab before registering or claiming the workspace
session once. `agent/controller/issued.rs` runs the prepared controller's final
spawn on a worker. After grant publication and the final record check it checks
cancellation and the preparation budget again. Immediately before transport
entry the controller takes the lease and bundle so an unwind cannot discard them.

The TUI joins one finished worker at a time in `issued/ready.rs`.
Only the same authorized admission
can accept the controller, start readiness tracking and receive queued requests.
A canceled, failed or interrupted handoff keeps the controller and exact
workspace cleanup together for checked stop. The deferred workspace checks live
in `app_manual_session/pending/cleanup.rs`. Revoking the grant freezes any
matching private binding receipt before the bundle disappears. A successful
reopen canceled before attachment keeps its machine reservation. Its new native
ID replaces the prior workspace reservation only after exact lock validation.
Final quit cancels and collects all issued work before releasing session locks.
A startup unwind before runtime assembly also drains outstanding manual spawns.

Skill uses the same worker through `app_skill_session/issued.rs`. The handoff
preserves the original key, handle, generation, definition, completion token
and focus intent. Only the same authorized Starting admission can accept the
controller. Adoption preserves an early completion signal and never allocates
a fallback tab. Close retires that run's signal slot immediately and keeps the
tab Closing until the worker and child settle. An unattached Closing tab
remains visible for cleanup but cannot be focused as a running Skill. Its
key also blocks a duplicate prompt through the Main fallback. Failed, stale
or interrupted handoffs pass the controller and `SkillCleanup` to the shared
shutdown retry queue. Ordered quit and pre-runtime teardown retire the canceled slots before
joining workers. The pending table keeps each issued token for comparison
through checked shutdown, so a retry cannot remove a replacement admission.

Ordinary receiver launches use the same controller worker. After preparation,
`app_brain/receiver/launch/preparing.rs` checks the exact Starting admission
and live claim. Typed forwarding functions keep its issuance call and the
worker's final spawn visible to the receiver architecture guard without
changing controller custody. `DurableReceiverRun::Issued` keeps the original attribution,
job, staged files and handle while the worker owns the controller. A tick
renews the claim and can service established cleanup fences. It cannot requeue
that launch as an unstarted job. Losing intent, registration with the server,
or launch authority revokes adoption. Close in `cancel_issued.rs` requests a
durable cancellation with local cleanup required, even before transport entry.

`launch_effects.rs` joins finished workers into a guard. Only a successful
worker with fresh authority can commit the launch observation. Brain reserves
the original empty tab slot exclusively, rechecks ownership, then installs the
controller and marks the admission Live. The guard retains rejected or
interrupted handoffs for checked cleanup. Only ordered shutdown or teardown
waits for unfinished work.

Recovery issues the same worker through the typed forwarding function in
`recovery_launch/preparing.rs`. `DurableReceiverRun::RecoveryIssued` keeps the
original Starting handle, preparation deadline, recovery claim, PID and
committed Resume registration. Ticks renew the claim and retain any exact
cleanup effect until the controller returns. Close, loss of permission or a
stale admission prevents adoption even if the worker has already finished.

`recovery_launch/effects.rs` collects the controller into `RecoverySpawned`.
The original Starting handle remains authoritative during `PostSpawnOwner`,
including an ambiguous launch commit. After validating the original admission
and confirming the durable launch, recovery allocates its Live tab and tracks
that new handle through the final owner check. An interrupted handoff retains
the controller for shutdown. A failed stop preserves the registration and
files for retry. Orderly shutdown leaves the exact cleanup fence for restart.

Owned controllers reject a second spawn while their current lease is held.
Before a new spawn attempt, `AgentTransport::prepare_spawn` checks transport
reuse. PTY refusal preserves the existing child, bundle, and owner lock even
without machine ownership; a drained PTY remains reusable.
A transport spawn error can follow a partial spawn, so an owned controller asks
`shutdown` for whole-group exit proof before releasing anything. Failed shutdown
retains the lease, private bundle, and owner lock; bundle or transient record
cleanup failures also remain retryable. A failed launch keeps its release
disposition through these retries, so it never becomes a reserved Main.
Normal shutdown marks `Stopping`, confirms group exit and bundle cleanup, then
releases the lease or reserves a successfully launched Main for this TUI.
Lost/damaged records block new claims but do not hold an already
stopped controller open. A stopped controller resets its shutdown latch immediately
before the next transport spawn call, after readiness and pre-spawn checks pass.
Even a partial spawn error with no retained bundle or lease permits caller cleanup;
a transport readiness refusal preserves the previous completed shutdown.
Without an ownership lease, spawn errors retain the existing frontend rollback
and private-bundle cleanup path, leaving transport shutdown to the caller.
Receiver callers therefore retain the first failed shutdown in their durable
cleanup state instead of consuming a second shutdown in the same tick. Both
ordinary and recovery callers inspect already pending owned cleanup before
trying shutdown; unowned failures still receive their first caller attempt.
Ownership errors retain actionable user messages but log only closed diagnostic
labels, including pending launch failures and their TUI error banners.
The pending preparation failure log identifies the tab by its fixed Main,
Additional, or Skill role and its generation. Admission and retry use the
exact typed target.

`PtyPane` implements `AgentTransport`. The main panel stores an
`Option<AgentController>` because its controller may be unavailable; every live
additional tab owns one `AgentController` directly. Keyboard, receiver,
draw, scroll, close, and event-loop code call controller semantics and never
construct frontend keystrokes. Busy-turn follow-up is one controller operation;
each adapter returns the complete native text and final-key sequence.
Claude's compatibility probe runs in disposable HOME/XDG roots to require Claude
Code `2.1.345` or later, the oldest build known to honor the private profile,
recognizing only one exact
`major.minor.patch (Claude Code)` output record. `pi` builds its launch from a
caller-chosen session id, declines project-local trust, points pi at exactly the
skills Brain selected, and loads its own lifecycle extension; its probe checks
the version floor and the appended flags in a disposable root, then reads this
machine's real model catalog offline to answer whether pi could run a turn at
all. `pi/sessions.rs` reproduces pi's own working-directory encoding so resume
evidence is the session file pi would have written. `agent/command_probe.rs` (split into `budget.rs` for the copyable 30 s /
authority-clamped monotonic `Budget`, `CancelToken`, and per-stage `ProbeStage`
caps, and `io.rs` for nonblocking `nix::poll` direct execution, incremental UTF-8
validation, and process-group teardown) runs resolved argv directly with
`env_clear()`, null stdin, selected `cwd`, and `process_group(0)` instead of
shell interpolation; overflow past the per-stream cap or invalid UTF-8 on either
stream is rejected rather than truncated, and descendants holding pipes after
leader exit are terminated with the owned process group. Each frontend's `probe.rs` retains only compatibility policy. `agent/preflight.rs`
(with `preflight/binding.rs` for `CheckedCommand` binding the verified executable,
sanitized `PATH`, forwarder chain, and Codex native vendor binary through pre-spawn
and post-spawn `recheck_fast` and instruction probes;
`preflight/context.rs` for allowlisted context-probe environment
sanitization; `preflight/layers/` for static configuration-layer inspection
across managed, user, profile, ancestor/repo-worktree, project, local, env, and
CLI scopes using a recursive duplicate-key-rejecting serde visitor in
`json.rs`; and `preflight/cache/` for streaming SHA-256 executable identity and
per-key single-flight `CapabilityCache`) parses, resolves, hashes, and
validates commands and static layers before any subprocess spawns. On a post-spawn
`recheck_fast` mismatch in `Preparation::spawn`, Brain terminates the child and
cleans up its bundle; if `transport.shutdown()` itself fails, Brain records the
spawned PID, retains `active_bundle` (and its exclusive `owner.lock`) on
`AgentController`, blocks duplicate spawns, and returns a distinct uncertain-child
error until explicit controller shutdown succeeds. Registry
compatibility callbacks receive `&Preflight`; isolated version/help checks run
in fresh `0o700` empty working and `HOME`/`XDG` directories with only
`probe_safe` options forwarded, while context-sensitive probes strip launch
identity, response paths, skill/receiver tokens, lifecycle bindings,
loader/interpreter variables, arbitrary hooks, and credentials. `CapabilityCache`
keys only successful executable capability reports by normalized argv (including
prefix), resolved file identity (device/inode, metadata, and SHA-256 digest),
expanded forwarder chain, and exact version, using per-key single-flight
coordination with cancellable, budgeted waits and never holding a process-wide
mutex during IO. Policy layers, pi's model catalog (`--list-models`, run fresh
in a disposable working directory), auth status, hooks, session history,
receiver claims, and probe errors are never cached.
`LaunchRequest::HookMetadata` is trusted input that adapters merge into the
explicit child environment. The plan-mandated `LaunchSpec::hooks` slot is
currently reserved and empty; `PtyPane` does not consume a second hook channel.
Receiver launches add the exact durable job token and its UUID-scoped
observation path to that metadata. Main-panel and skill-session requests omit
both values. The registry installs one normalized observation bridge and
declares every managed event and exact source health check for Claude, Codex,
and pi, so startup reconciliation replaces stale bridges without
discarding unrelated user hooks. Hook entries are managed by exact canonical or
explicitly known legacy command values, never by a basename shared with a user
script. Claude and Codex commands first require Brain's explicit `BRAIN_ROOT`
launch environment, which makes project hooks inert in direct frontend
sessions before any Python process starts.

### `access/`

Portable access policy. `mode` owns the two stable config values; `prompt`
builds the trusted advisory text and deliberately naive literal outside-root
warning; `capabilities` snapshots mode plus prompt; `skills` resolves portable
logical names against the selected machine record; `enforcement` models honest
frontend evidence and levels; `artifact` owns symlink-safe validation and
removal below the selected workspace's trusted UUID cache root; `mcp` owns the
machine schema plus frontend runtime translation; `store` strictly
loads portable config, preserves unrelated keys, and
publishes mode changes through a synced same-directory atomic replacement. It
also validates or seeds the selected record before readiness, a new record
before publication, and every record when listing or explicitly migrating the
whole registry. Main, receiver, resumed, fresh, and triage launches all construct policy
from the selected workspace, resolved actor, and already-loaded portable
`Config`. Main and triage launch paths attach the same resolved capability plan.
The controller validates the plan's mode and credential provenance before a
frontend can render artifacts or reach the transport. Unrestricted launch
assembly bypasses portable and machine capability parsing, preserving normal
frontend pass-through even when unused capability data is malformed. TUI setup
implements the same distinction before `App` construction: access mode and live
settings remain strict, but unrestricted mode does not deserialize the unused
logical capability lists.
Inbound prompt text is not an input to policy construction.
The main-panel launch path also resolves the capability plan and adapter-owned
response identity before claiming a free resumable session. A later controller
launch failure releases the instance claim and clears the attempted response
identity.

### `users/`

The strict schema-1 portable people registry at
`<workspace-root>/.config/users.json`. `id` validates exact lower-case kebab
person IDs; `normalize` canonicalizes unambiguous phone numbers and
case-normalizes email addresses without provider-specific rewriting; `model`
and `validate` reject unknown schema fields and ambiguous enabled identities;
`email_setup` shares inbound collection and restricted outbound selection across
user creation and setup; `User::validate_email_configuration` enforces both
directions at configuration boundaries while legacy parsing remains repairable;
`store` publishes canonical JSON through a same-directory atomic replacement;
`transaction` coordinates grouped registry and assignment changes with a
portable recovery journal plus a workspace UUID-scoped machine lock; and
`command` owns pure add/update/remove mutations plus the inactive legacy
conversion proposal; and `assignment` holds the pure map from raw `assigned_to`
values to the members that replace them, shared by the migration cutover and
`brain user reassign`; and `select` holds the pure numbered-option helpers
(`local_user_choices`, `numbered_rows`, `interpret_row`) shared by the
`brain user` prompts and by readiness repair's "Who is this machine?" roster
picker, so both offer the same rows and read the same answers. A pending grouped transaction restores the old generation
before the next portable-user load. The selected machine record's
`local_user_id` must name one member when this portable file exists. It
identifies a person, not a device, owner, creator, or authorization principal.
The same ID may be selected on multiple machines for that same person; there is
no cross-machine identity split or audit identity.

`command/` owns the workspace CLI: `mutate` turns collected values into pure,
validated registry-only decisions and owns registry-only mutations;
`preflight` applies and validates registry-only prompt answers before migration;
`provision` owns create/attach filesystem and persistence transactions; `list`
renders deterministic themed output; `prompt` collects omitted human values
from `/dev/tty`; and `mod.rs` stays focused on dispatch and re-exports.
Root normalization is pure:
it resolves a relative input against an explicit current-directory base and
removes lexical `.` / `..` components without requiring the path to exist or
canonicalizing symlinks. A relative root requires an absolute injected base;
otherwise context construction returns a typed error rather than storing a
relative root.

The sole machine-global registry is `$XDG_CONFIG_HOME/brain/env.json`, falling
back to `~/.config/brain/env.json`. Its schema version is exactly `2`; every
canonical workspace key owns one complete, siloed `WorkspaceRecord` (UUID,
root, aliases, local user identity, receiver switch, and machine environment
map). Selection borrows exactly that record and never copies or merges another
workspace's environment. Whole-registry validation rejects ambiguous selectors,
duplicate UUIDs, a missing default, and exact or ancestor/descendant root
overlap after absolute lexical normalization. `RegistryStore::transaction`
acquires the interprocess lock before any load and holds it through mutation,
whole-candidate validation, atomic persistence, live-value replacement, and
create failure reporting. Lock timeout errors retain the lock path, owner PID when
available, and wait duration. The stable adjacent lock database is never
unlinked; the existing `rusqlite` dependency holds `BEGIN IMMEDIATE` for the
transaction lifetime. The lock database remains zero-length: it has no schema
or data writes and uses `journal_mode=OFF`, so locking needs neither
initialization nor journal files. This also lets registry persistence report
its own permissions failure in a read-only parent. SQLite releases its OS lock
on normal close or process exit. A stable owner sidecar supplies the diagnostic
PID. Atomic replacement remains a separate persistence guarantee.

When bootstrap policy permits registry access, `registry::migrate` checks this
fixed file before ordinary command dispatch. A current-schema registry is
returned without any write. Otherwise
it converts the legacy flat object into exactly one default record, resolving
the root from flat `root`, then the read-only legacy pointer, then
`<home>/brain`; the result is tilde-expanded and lexically normalized without
requiring the directory to exist. The new record receives no aliases,
an empty local-user placeholder, a de-duplicated receiver switch, and all other
machine-local flat values inside its `env`. It creates the root and the first
matching portable manifest before persisting the registry. If that root already
contains a valid portable manifest, migration adopts its workspace UUID and
receiver-ingress UUID without changing its bytes. Only a missing manifest
causes migration to generate those identities. Access policy is
deliberately not machine-local; readiness remains incomplete until this
machine's local user ID is supplied.

Before replacing an existing flat file, migration creates an adjacent
exact-byte `env.json.legacy-backup` (or the first free numeric suffix), then
uses the atomic registry store. Re-running sees the current schema and preserves both the
UUID and registry bytes without another backup. Registry-only create and attach
collect and validate their complete request before classifying the machine or
migrating. An existing
`env.json`, legacy `$XDG_CONFIG_HOME/brain-root` pointer, or `<home>/brain`
directory is legacy-install evidence and is migrated first. Only a genuinely
fresh machine with none of those sources lets the requested create/attach
become the first record. Workspace commands then load the registry explicitly and
never project through the compatibility view. `workspace create` creates only
its requested root after validating the complete registry candidate. It
tracks every missing root-directory component it creates. If later directory
creation or registry persistence fails, Brain never deletes those paths:
safe Rust 1.88 path APIs cannot atomically couple ownership verification with
deletion. A composed error keeps the original provisioning or persistence
error as its source and lists only the paths this invocation created, deepest
first, for manual inspection and cleanup. An `AlreadyExists` result is an
ownership race, not successful provisioning and is never added to that list.
`attach` requires an existing root with a strict compatible manifest and adopts
its UUID. Invalid manifests, duplicate UUIDs, and already-registered or
overlapping roots fail without changing registry bytes or root contents. Rename,
aliases, default changes, and removal use `RegistryStore` transactions. Adding
an alias already present on the same record is a typed error rather than a
successful no-op. Removal detaches only the record. Bootstrap resolves
`--workspace` once into `CommandContext`; env writes revalidate canonical name plus
UUID under the registry transaction, and all ordinary config, personalization,
task, reindex, sync, receiver, and TUI paths consume that same selected context.
Legacy root helpers remain only inside the tested one-time migration boundary.

Deserialization has a single trusted boundary: JSON first enters a private raw
schema DTO, then conversion runs the same pure whole-registry validator used by
mutations. Public `Deserialize<MachineRegistry>` uses that conversion, so a
successfully deserialized value is fully valid. `RegistryStore` parses the raw
DTO itself so structural JSON failures retain operation and path context while
domain failures retain their typed `RegistryError` variants. Storage failures
likewise retain their operation, primary and related paths, IO error kind, and
message.

After selection, bootstrap constructs one `WorkspaceContext` before passing it
to ordinary commands. Context fields are private and accessors expose
only immutable views, so callers cannot desynchronize the workspace UUID from
its UUID-derived runtime paths.

### `settings/`
The persistent config store (`<brain-root>/.config/config.json`) and the
`brain config` command. Owns the raw JSON read/modify/write, the declared-
variable schema, get/set/list (with the aligned, colored `config list` table),
and the `markdown-to-pdf` prerequisite: auto-discovery (PATH → conventional bin
dirs → login-shell resolution of a function wrapper), validation, and the
fail-fast red-`❌` startup gate. Pure decision helpers (schema resolution, table
layout, message wording, shell-output parsing) are unit-tested; the IO shells
are thin. Split into `store` (JSON IO), `schema` (`VARS`/`Resolved`), `vars`
(get/set/resolve), `portable` (the three receiver-identity variables the
portable users roster superseded, plus the note and the `config set` refusal
they need), `render` (the `config list` table), and `markdown_pdf` (the
prerequisite). `vars` resolves a superseded variable from the roster before the
config store, so `brain config` reports the value brain enforces. See
[config.md](config.md).

### `env/`
The machine-local env store (the schema-v2 workspace registry at
`~/.config/brain/env.json`) and the `brain env` command. Same pure/impure split
as `settings/`: `store` (registry-scoped read/write of the *selected* record's
`env` map, rejecting structural keys at the save boundary), `schema` (the
declared `VARS`, `is_structural`, and `is_sensitive`), `vars` (get/set/resolve,
including the root-based `resolve_all_at` that resolves any workspace's rows from
its own root), `migrate` (legacy pointer/flat-env → first v2 record),
`breakdown` (assembling the whole-machine `brain env` view: machine-global rows
plus one `WorkspaceEnv` block per registered workspace plus the `VarDoc` legend;
`assemble` is pure, `collect` the registry-reading shell), and `render` (turning
a `Breakdown` into themed text; pure given a `Theme`). `brain env get`/`set`
stay scoped to the selected record while the list view spans the machine.
See [config.md](config.md) and [data-model.md](data-model.md).

### `personalization/`
The personalization store — content *about the workspace's people*, one persona
per portable user ID, at
`<brain-root>/.config/personalization.json` (beside the config store in
`settings::config_dir()`; it is just another brain config, inside the brain root
so it travels with the brain). Split into `persona` (one member's schema +
parse), `store` (path resolution in the brain config dir + load/save), `tags`
(the `TagStyle`/`TagStyles` model, the
generic defaults `mit`/`personal`/`work`, and pure label resolution with
raw-name fallback), `runtime` (explicit selected-workspace style loading for
the TUI's retained `App` state, from the local person's persona), `command` (the
`brain persona` show/list/get/set/edit logic — pure helpers + thin IO),
`workspace/templates.rs` (the `AGENTS.md` a new workspace is seeded with,
embedded from `templates/workspace/`),
`personas` (the user-ID-keyed store plus its schema-1 migration), and
`onboarding` (the skippable prompt, plus the pure decisions behind the
missing-persona gate every command runs at bootstrap). The task renderer's
`type_label` delegates here, so the public binary carries no personal taxonomy.
See [config.md](config.md) and [data-model.md](data-model.md).

### `skills/`
The brain skill pipeline (sub-project B): render the bundled skills into the
selected workspace's `.agents/skills` directory and fan them out to project
frontends (Claude and **Codex**; pi is pointed at `.agents/skills` directly). Split into `model` (the shared `Skill`/`SkillFile` type), `embed` (the
`include_dir!`-embedded `skills/` dir → bundled `Skill`s), `plugin` (whole user
skills discovered from `<root>/.config/plugins/<name>/`), `extension` (parse a
`<root>/.config/extensions/<skill>.md` into named `[hook]` sections + catch-all,
and `apply` it to a base `SKILL.md` at `<!-- brain:ext hook -->` markers,
producing a *new workspace copy* only — never the repo/plugin source; unmatched
content lands in a trailing "Personal extensions" section), `render` (base skill
→ installable files, injecting the extension into `SKILL.md`), `layout` (the
workspace `.agents/skills` dir + frontend dirs, and the pure `link_ops` target
computation), `install` (checked source loading and rendering),
`install_transaction` (lock-scoped ownership planning, staged publication,
recovery and fallible success stamping), `prune` (pure stale-name selection),
`reconcile` (registry enumeration and receipt-aware refresh), `receipt` (the UUID state DB binding),
`repair` (one invocation-owned refresh result and aggregate rendering), and
`command` (selected/sandbox sync and capability status).
Bundled knowledge instructions now have four focused owners: `projects` for
project lifecycle and task linkage, `process-capture` for input accounting,
`organize` for filing/retrieval/local reindex, and `brain-sync` for cloud sync.
`second-brain` retains routing and old anchors only. The canonical shared
reference is `skills/projects/references/task-project-link.md`; its old todo
path forwards without duplicating procedures. Conditional detail lives in
project metadata/IP references and the organize resource-index reference.
`tests/brain_skill_contract/` checks catalog availability, real Markdown links
and anchors, explicit slash routes, and compatibility destinations in source
and rendered output. Fenced/inline examples are not file targets.

The pure `compatibility/` foundation owns the audited legacy hook destinations,
logical capability-name expansion, raw extension source bytes and block origins,
and current/0.105.3/0.101.0 extension projections. Its `hooks`, `names`,
`projection`, and `provenance` modules perform no filesystem writes. Downgrade
returns one before/after `SourcePatch` per destination with per-block provenance;
the package coordinator can validate and journal those patches before publishing.
The foundation is separate from the install/publication integration.

`compatibility/snapshot` adds the checked read boundary shared by ordinary,
selected-capability, and installer rendering. `render::compile_catalog` keeps the
complete projection in `model::CompiledSkills`, including unselected consumers,
and emits the portable workspace body plus a framed source fingerprint. Its
`compose_package` method plans the instruction document and binds the receipt to
that fingerprint for the existing package transaction. Bundled provenance in
`Skill` controls the common read-AGENTS prelude and generated task-context
references; plugin prose and resource layout remain user-owned. No compiler path
writes workspace instructions independently of the installation transaction.

The transaction's focused `identity`, `inspection`, `ownership`, `snapshot`,
`journal`, `disposal`, `validation`, and `legacy` modules share one bounded installation boundary.
The `package` facade and its focused planning, validation, source, restoration,
and archive modules extend that same transaction to workspace instructions,
`allowed_skills` field patches, and audited legacy extension projections.
Skill-only callers preserve existing package ownership metadata.

Every install holds an exclusive OS advisory lock on the persistent
`<workspace-cache>/skills-install/install.lock` inode. Registered identities
must match the portable workspace UUID before any install state is created.
A sandbox addressing a portable workspace shares its UUID cache and lock;
a genuinely nonmanifested sandbox uses its own canonical root's `.cache/brain`.
Sandbox sources remain `extensions/` and `plugins/`; selected workspace sources
remain `.config/extensions` and `.config/plugins`.

Regular stage and backup files are created exclusively and never follow an
existing destination symlink. Bounded state reads open their leaf without
following links. All generated files and preserved extras are built in nonce-bearing sibling
staging slots on each destination's filesystem. Before live renames,
`pending.json` durably records versioned intent, identity, previous/next
manifests and complete typed before/after fingerprints. Recovery validates
allowlisted relative paths and every artifact before making changes. Before
manifest publication it restores original trees and frontend objects; afterward
it verifies the complete installation, retries the success stamp, and cleans up.
If old and next manifests are byte-identical, complete after-fingerprint
verification permits finishing the equivalent committed state; this does not
identify which physical manifest rename occurred. Partial states roll back only
after all rollback artifacts authenticate. Unexpected edits retain evidence and
report a conflict. Rollback durably records its intent, detaches installed output
into derived discard slots, and restores intact backups before disposing of any
artifacts. Durable disposal phases accept missing children as prior deletion
progress while refusing new or changed content. Live trees remain complete during
disposal. Unjournaled reserved stages are retained as evidence and excluded from
user-skill discovery. Preflight checks the encoded manifest and longest journal
phase against the same 16 MiB bound enforced on every state read and write.

`managed.json` records the exact schema version, workspace UUID, binary version,
compatibility revision, and SHA-256 map of generated regular-file paths. Missing
owned files can be repaired; present changed bytes or changed types conflict.
Schema 2 keeps instruction ownership and config/source provenance separate from
that skill-path map. Instruction revision 3 requires the entire AGENTS document
to be one generated frame; prefix, suffix, and body edits trigger repair.
Replacing the document compares its entire observed before-file, and existing
modes survive publication. Inline user text is replaced; customization lives in
checked extension sources. The first observed instruction file or its absence,
recognized removed legacy spans, field patches, and canonical
projection inputs remain available as restoration evidence. Schema-1 manifests
and interrupted journals remain readable. The same package metadata retains a checked,
content-digested workspace extension snapshot. Older metadata without that snapshot
is readable but requires whole-package repair before a controller launch.

Explicit legacy publication restores verified instruction ownership and commits
an actual schema-1 skill manifest with newer fields omitted. It retains a
UUID/root-bound, digest-addressed package archive under
`skills-install/package-backups/` before replacing live artifacts. The same
commit boundary controls skills, instructions, configuration and legacy sources;
no second manifest rewrite is needed. Completed legacy publication removes its
schema-2 pending journal. `InstructionRestore` can supply a target contract bound
to the audited next binary version. That mode replaces the verified current frame
in place. Historical revision-1/2 receipts preserve their exact user prefix/suffix;
current receipts require a whole generated frame. With a missing frame it keeps
surviving user bytes and appends or creates the supplied core. It does not restore
legacy spans as a second core copy or resurrect stale user text. Target auditing
belongs to the caller; desired output never proves ownership of existing bytes.
Without a target contract, restoration uses the retained inverse evidence.
A retained archive can also describe an interrupted
attempt, so it is evidence rather than proof that a downgrade committed.
`LockedInstall::retained_packages` returns typed candidates with previous/target
manifests, package metadata and per-path before/after artifacts after bounded,
no-follow, digest, identity, path and transition validation. The composing caller
must establish applicability against the current post-images before using one.

Unknown extras retain bytes, permissions and literal symlink targets. Removed
skills lose only recorded generated files and exact owned frontend links;
remaining extras stay in an unmarked residual directory. Unmarked user skills
are preserved and receive absent frontend links, but their unproven dangling
links are never swept. Frontend targets use `../../.agents/skills/<name>`.
Existing foreign links, files and directories are protected.

First adoption requires a regular `.brain-rendered` marker containing a valid
Brain version and retains a verified complete backup in
`skills-install/legacy-backups/<transaction-uuid>/`. Historical edits cannot be
inferred from that marker. New rendered paths may replace old paths only after
backup; unknown legacy references and disappeared legacy trees remain preserved.
Plugin/core name collisions, invalid render inventories, or partial/unreadable
plugin and extension sources fail before publication. Ordinary rendering leaves
sources unchanged. Explicit legacy packages alone can publish audited additions
to `.config/extensions/todo.md` and `.config/extensions/second-brain.md`.
Canonical projection inputs remain untouched and are checked independently of
the destination before planning, publication, and recovery.

For workspace-only launches, `layout` and `install` also render selected skills
under the workspace UUID and actor cache without creating registry or frontend
links. A machine skill is read only from its exact configured absolute
directory; the source directory, `SKILL.md`, and every descendant must be real
files or directories rather than symlinks. `resync_skills()` (the A seam) runs the pipeline, gated by
`skills_auto_sync` (**default `true`** since the B4 cutover) so a mutation
re-renders workspace skills; setting it `false` suppresses optional mutation refreshes.
Mandatory bundled compatibility repair remains enabled. The pipeline never writes the user's global agent
registry or global frontend skill directories. See
the B spec under `docs/superpowers/specs/`.

**Receipt-aware compatibility reconciliation.** The mandatory machine migration
callback runs the revision-aware coordinator before ordinary dispatch; selected
bootstrap and TUI startup reuse that result. Registered roots are read
without selected readiness, in canonical-name order. Missing roots remain
pending without being created; identity or install failures do not prevent the
other roots from being attempted. No machine-wide skill done marker is used.
The historical 0.102.25 and split 0.106.0 callbacks share one `RefreshAttempt`,
including explicit installer traversal. The TUI does not repeat the all-root pass
or rewrite an already-current installation.

The authoritative `meta('skills_install_receipt')` JSON stores binary version,
compatibility revision (currently 2), and the SHA-256 of the committed managed
manifest. It is written atomically with the legacy `skills_synced_version` key,
under the install lock, only after successful publication. Publication acquires the
UUID sync boundary before the install lock; downgrade settlement keeps its existing
operation/task locks between those boundaries. Recovery precedes
currentness; a committed install with a failed DB stamp retains its journal for
retry. An equal receipt is current only when the managed files and frontend
links are intact. Missing artifacts are repaired; modified owned files conflict.
Mandatory compatibility refresh ignores `skills_auto_sync` without changing it.
Compatibility refresh takes the workspace sync and install locks through the
bounded 30-second wait in `src/skills/reconcile/lock.rs`; explicit refresh keeps
immediate typed busy errors. `reconcile::is_contention` classifies both:
compatibility rows become `Deferred` (the stale receipt makes the next
invocation retry), explicit rows fail as `sync_busy`.
Explicit repair also compares current extension/plugin sources through the same
ownership planner, even when the stored receipt already matches.

`skills sync --all-workspaces [--json]` is a registry-only repair invocation.
`main` gives it one entry point before selected bootstrap. It attempts mandatory
startup once in normal order, retains any failure, then completes its independent
skill repair report. Ordinary commands and `__migrate` remain fail-fast. One
invocation-owned NotRun/Finished slot retains fatal enumeration errors and root
outcomes; the dedicated migration callback can reuse it. Generic dispatch refuses
this route rather than accidentally rerunning startup or refresh. JSON stdout
contains one versioned aggregate, even with `--verbose` or a logger failure.
Startup, logger and enumeration failures remain top-level diagnostics; a hook
failure does not turn successful skill repairs into failed skill outcomes.

The bundled `agenda` workflow declares `agenda:after-build` (legacy
`todo:agenda-after-build`) as a generic
no-op hook. If an installed extension adds a post-build step, that runtime step
owns every input and output path and passes optional markdown to the generic
helper explicitly. Core does not discover extension artifacts or external
service state.

### `entry.rs`
`Bucket` (Projects / Areas / Resources / Archive; declaration order =
display order, Archive last) and `Entry` (absolute selected-workspace `path`,
home-abbreviated `display`, `bucket`, `is_dir`, `is_hidden`).
`collect()` walks each root with `walkdir`, skips hidden files
(`.`-prefixed) and the root itself, and tags every entry with its bucket,
whether it is a directory, and whether it is hidden.
`is_dir` is recorded during the walk, where
`walkdir` already knows it, so neither the tree builder nor the picker's
palette context needs a per-selection `is_file()` syscall. `is_hidden` rides
along with it so a consumer that styles or filters a hidden row never
re-splits the path; `hidden_below` is that one rule — **any** component below
the walk root starting with a `.`, not just the final segment, so a plain name
inside a dotted directory is hidden too. `collect_with(…, Hidden::Include)` is
the same walk without the prune, for the tree's hidden-files toggle; plain
`collect` (`Hidden::Skip`) is unchanged and is what the search picker always
uses. Missing roots are silently skipped.

### `search/`
The pure core behind `brain search`. `bucket` names the places a search covers
(`Bucket`, whose declaration order is the result order with `archive/` last,
and `Bucket::selected` for `--in`); `matcher` owns `Query` (whitespace-split
words matched ignoring case) and the per-file hits (every matching line, else
one path-only hit); `walk` reads the files (`walkdir` under each bucket with
the dotted-name rule from `entry::hidden_below`, `.md`, `.txt`, and `.csv`
only, at most `MAX_FILE_BYTES`, unreadable or non-UTF-8 files skipped); and
`report` orders, counts, and truncates into the serializable `Report`. `run` in
`mod.rs` is the glue. The CLI is `cli/search.rs` (`NotesSearchArgs`); the
shell, the interactive fallback for missing terms, the narration line, and the
themed rows are `command::search`. It shares nothing with the picker: the
picker fuzzy-matches names for a person, this reads contents for a script.

### `picker/`
The ratatui fuzzy picker. The `App` type lives in `picker/mod.rs` (so every
submodule reaches its private fields); the impl is split into `haystack`
(match preprocessing), `filter` (constructors + `refilter` + grouping), `nav`
(query edits + cursor + scroll), `selection` (highlighted-entry accessors +
shell-owned palette/confirmation construction data), and `view` (`draw_into`). `App` **owns** its entries (so the persistent
shell can `set_entries` to rescope a bucket in place), precomputed
`HaystackBuf`s, the query, the current matches, and the interleaved
header/match `display_rows`. `refilter()` runs nucleo substring matching,
sorts matches by bucket then score then walk order, and rebuilds the
section-grouped rows. Navigation (`move_up`/`down`, `page_*`,
`ensure_visible`) keeps the cursor and its section header on screen.
Rendering is delegated to `render.rs` and exposed as `draw_into(f, app,
area)` so `tui`'s embedded search panel paints it. It owns no modal state:
`selection` returns the highlighted entry as the palette's `EntryContext` (its
filename, bucket-relative directory, and whether it is a file / markdown), which
the shell folds into the `PaletteContext` it opens the palette with. The `App` is driven
key-by-key by the search view (`tui/search_view.rs`): `Enter` opens the
selection in place (a directory falls back to a Finder reveal), `Ctrl-Enter`
reveals, `Ctrl-G` confirms a markdown→PDF conversion, `Ctrl-D` confirms a
trash, and a confirmed palette row runs its action. Every action happens in
place; the shell never tears down on a selection. On `Accept`, Delete trashes
the path and `drop_path`s the entry (`reload_entries` keeps the query), and
the picker stays open.

### `tree/`
The brain-directory view's **tree sub-view**, the search picker's sibling.
Everything here is pure — it reads `Entry::is_dir` rather than the filesystem —
so the shape of the tree, its root, and its keymap are all testable without a
temp dir.

- `mod.rs` — `TreeView`, the state: the root it is showing, the brain root that
  ceilings it, the built `TreeItem`s, the widget's own `TreeState`, the
  directory the synthetic `../` row re-roots to, and whether dotted names are
  rows (`show_hidden`). `explore` builds it from a target (root, opened
  ancestors, selection); `collapsed` builds the cursor-free explorer (`Ctrl+E`)
  at the brain root with nothing expanded and the first row selected; `reroot`
  moves the root and drops the selection; `rebuild` refreshes in place, keeping
  the cursor unless the new entry set no longer renders it (a refresh after a
  delete must not leave the cursor naming the trashed path, and hiding dotted
  names must not leave it on a row that is no longer drawn).
  `select_first_sibling` / `select_last_sibling` are `H` / `L`.
- `root.rs` — where the tree opens and how far up it may walk. `scope_root`
  derives the root from the entries' buckets (one bucket → that bucket's
  directory, several or none → the brain root), so there is no stored scope to
  drift from the entries; a bucket's directory name comes from
  `Bucket::dir_name`, the one bucket-to-directory mapping. `covers` answers
  whether a target sits inside the tree a given entry set would open, which is
  what tells `explore_entry` to widen instead of opening a tree the target is
  not in. `ascend` is the single place the "never above the brain root" rule
  lives; `shows_parent_row` is defined in terms of it, so the `../` row can
  never offer a move the model would refuse.
- `build.rs` — the flat entry list to nested `TreeItem`s: children keyed by
  parent (each one a `Node` carrying `is_dir` plus the hidden flag),
  directories sorted before files (each case-insensitively), the `../`
  leaf prepended off-root. Every row's text is a styled `Line`, not a bare
  `String`: `label_for` names it (directories gain a trailing `/`) and
  `row_line` colours it through `render::tree_row_style`. `group_children` is
  also where the hidden-files choice is applied — dropping a hidden entry
  there drops the ancestors it would have synthesized — and synthesized
  ancestors, which have no `Entry`, take their own flag from
  `entry::hidden_below`, the same rule the walk uses. Also `identifier_path` /
  `opened_for`, which address a node by its full root-relative identifier path
  the way the widget does.
- `siblings.rs` — `sibling_bounds`, the pure search for the first and last row
  of the selected node's own level, over the built items rather than over
  `TreeState` (whose navigation reads the identifier list from its last render
  and is inert before the first draw). Backs `H` / `L`.
- `kind.rs` — `FileKind` and `classify(path, is_dir)`, the pure colour class of
  a row: directory, runnable, note, data, rendered, archive, other, plus the
  synthetic `ParentRow`. Extension-driven and case-insensitive, with `is_dir`
  winning over the extension and an extensionless name reading as a note. The
  colours themselves live only in `render::tree_row_style`.
- `input.rs` — `handle_tree_input`, one keystroke to one `BrainDirEffect`.
  Movement mutates the widget state and yields `BrainDirEffect::None`, because
  navigating is not a command. `navigate` also restores the previous selection
  whenever a move would empty it, so no keystroke can leave the tree without a
  cursor.
- `view.rs` — `draw_into`: header / separator / `Tree` widget / footer, in the
  same bordered sub-rect the search panel uses, so the two sub-views are
  visually interchangeable. Its `highlight_style` is
  `render::selected_row_background()`, which names no foreground: the widget
  paints the highlight over the row it already drew, so a colour there would
  erase the kind hue of whatever the cursor is on.

Glue lives in `tui/tree_view.rs` (below), and the sub-view axis itself is
`tui::state::BrainDirView` on `ShellState`. The methods that read the picker's
entries and the tree's widget state together sit in
`tui/state/shell/tree.rs` — a child module of `shell`, so it can reach those
private fields without widening the aggregate's surface.

### `tui/palette/`
The one command palette, and the only place a command is declared.

- `command/` owns the **vocabulary**: `Command` is
  `Global(GlobalAction) | Task(TaskCommand) | Entry(EntryCommand)`, and a
  command's variant is exactly what it needs before it can run — nothing, a
  task/habit, or a brain-directory path. `catalog.rs` is the ordered table plus
  the two row builders (`catalog_rows` for the palette, `task_action_rows` for
  the actions modal); `naming.rs` turns a command plus a context into a row
  label; `labels.rs` elides an overlong filename or path so one row can't
  stretch the content-sized modal.
- `context.rs` is `PaletteContext` — the highlighted task, the highlighted
  entry, the workspace's assignment capabilities, the receiver and daily-triage
  toggles, the panel side, and the session snapshots — plus `task_target` /
  `entry_target`, which decide whether a command can run straight away. A
  target counts only while the view that owns it is showing, so a task
  selection sitting behind the brain-directory view is not treated as one.
- `state.rs` builds the two surfaces: the global palette and the task actions
  modal (`Enter` on a task), which is the task-scoped slice of the same table
  bound to that entry.
- `target.rs` is the other half of the invariant: `TaskTargetPicker` (a
  filterable list of every task, matched on ID or name) and `EntryTargetPicker`
  (the brain-directory fuzzy picker, boxed as a modal) ask for the target a
  generic row lacked, then run the command they were opened for. `stuck.rs` is
  the picker of **Clear a stuck session**, whose rows come from the machine's
  ownership record instead of this TUI.
- `model.rs` is the generic filterable widget state (rows, filter, selection,
  key handling) with one `PaletteControls::COMMANDS` set — the union of what
  the two pre-merge palettes each accepted. `sessions.rs` supplies the
  per-session data rows the catalog splices in after the session block.

The catalog is **complete**: every declared command is listed in every context.
What changes is a row's wording (named when its target is in context, generic
otherwise) and, for a generic row, that running it asks for the target first.
The only rows a workspace can lack are the assignment controls, which turn on a
workspace capability rather than on app state. Stable `SessionTabId` values flow
through `BrainPanelState::all_open_session_rows()` into
`GlobalAction::ShowSessionTab(id)` for every open non-Main tab (Additional
Manual, Skill, and Receiver) with its occupied 1-based slot hint, while Main is
represented by the static contextual `GlobalAction::ShowMainBrainSession` row
(`Focus Main` when admitted, `Reopen Main` when absent). Rename builds an
all-session snapshot at execution time, sorts actionable Additional Manual
entries first, and keeps disabled Main, Skill, and Receiver entries last. Close
builds a fresh snapshot via `close_session_rows()` listing every admitted tab
(Main, Additional Manual, Skill, and Receiver) in projected order followed by
waiting skill requests without slot numbers; every Close row is closeable with
zero disabled entries. The shared state owns
the filtered row indices and key handling (each row's matchable text includes
its 1-based number) and returns `Continue`/`Confirm`/`Cancel`; `Cancel` (Esc)
drops the overlay rather than exiting. Rendering for all four list surfaces goes
through one `draw_palette_view`, which sizes the modal to its widest row and
scrolls a list too long for the terminal.

### `confirm.rs`
The shared yes/no confirmation modal. Like the palette, it has **no screen of
its own**: the shell holds a `Confirm { path, kind, yes }` in its active overlay, the host
drives its pure `handle_key` (returns `Continue`/`Cancel`/`Accept`), and paints
it with `draw_modal` as a centered overlay. `ConfirmKind` selects the flavor:
**Pdf** (green, defaults to Yes; opened by `Ctrl-G` on a `.md` file) and
**Delete** (red, defaults to **No** because it's destructive; opened by
`Ctrl-D` on any entry). The pure `accent`/`title`/`question` helpers key off
`kind`; on `Accept` the host converts (Pdf) or trashes (Delete) in place. The
key handling, the kind-keyed chrome, and the button styling are unit-tested.

### `render/`
Pure functions that build styled ratatui `Line`s for the picker (header,
input, separator, section header, entry with coalesced highlight spans,
empty state, footer) plus the Tokyo-Night palette constants. No state,
no IO — every function maps inputs to a `Line`, which is why they're
cheap to unit test. The tree sub-view's two row styles live here as bare
`Style`s rather than `Line`s, because `tui_tree_widget`'s builder API takes a
`Style` directly: `tree_row_style(kind, hidden)` is the only place a hue
appears, and `tree_row_selected_style(kind, hidden)` derives the cursor's row
from it.

`oklab.rs` is Björn Ottosson's sRGB ↔ Oklab conversion (one matrix pair, two
transfer functions, no dependency) plus the single operation the cursor needs:
`lighten(color, amount)` raises a colour's perceptual lightness, leaving the
chroma axes alone so the hue survives. Non-`Color::Rgb` variants come back
untouched, so it is total without guessing at a terminal's own palette. See
`docs/decisions.md` for why the cursor brightens rather than only bolds.

### `screen_text.rs`
Pure functions between brain's text and ratatui: `text`, `line` and `lines`
turn each tab into one space and put a stand-in of one column for each
half-width katakana sound mark, and `restore` maps the stand-ins (and the agent
panel's U+FFFD placeholder) back in the drawn frame. `restore` also forces the
width of each wide cell and skips the columns it covers, so nothing is written
to them until the character goes, and blanks a character the end of a row cuts
short, except an emoji that only U+FE0F makes wide, which is forced to fit.
`blank_cut_characters` blanks a wide character that the last column of the agent
panel cuts, and `match_panel_widths` forces the agent panel emulator's width on a
character ratatui counts differently. Every surface that can show outside text
routes it through the first three, and each of the three terminals (the shell, the
checklist and the log browser) calls `restore` at the end of its frame. A new
surface does the same; `docs/decisions.md` says why. Add the new surface to
`src/tui/app_brain/tests/screen_surfaces.rs`, which checks that a tab in outside
text keeps its column there.

### `open_target.rs`
Pure decisions about acting on a picked path: `is_textlike` (extension
allowlist; extensionless files count as text) and `finder_target` (a file
reveals its parent dir, a directory reveals itself). It also holds the
new-tab opener: pure builders (`edit_shell_command`,
`iterm_new_tab_applescript`) plus thin impure spawners (`open_in_editor_tab`,
`open_with_system`) the persistent shell uses to open files without tearing
itself down — text → a new iTerm2 tab, everything else → system `open`.
On a sync protocol 2 workspace the tab line first runs `brain sync protect
--owner-pid $$` and then `exec`s the editor (`EditProtection`, plan unit
M5.8; see integrations.md). The
thin `copy_to_clipboard` and `copy_text_to_clipboard` wrappers delegate to
`crate::clipboard` without shell interpolation: `pbcopy` locally on macOS,
`wl-copy` / `xclip` / `xsel` on local Linux, and OSC 52 over `/dev/tty` for
SSH and tmux sessions (see "`logging/` and `clipboard.rs`").
The PDF path lives here too: pure `is_markdown` (strictly `.md`) and
`pdf_output_path` (colocated, same stem, `.pdf`), plus the impure `create_pdf`
(drop any existing same-name PDF, then shell out to the user's
`markdown-to-pdf` script) that the "Create PDF" command calls. The delete path
mirrors this: pure `trash_applescript` (a Finder `delete POSIX file` line,
path escaped) plus the impure `move_to_trash` that shells out to `osascript`,
so the "Delete" command performs a recoverable, user-style trash rather than
an `rm`.

### `capture_note.rs`
Creating a note in the user-managed `capture/` in-basket, behind the palette's
**Create a new capture note** row. The decisions are pure: `timestamp` /
`now_timestamp` render the empty-input default title (`%Y-%m-%d:%H-%M`),
`helper_text` words the hint the modal shows under its input line,
`kebab_case` turns a typed title into a filename stem, `CaptureNote::compose`
pairs the verbatim `# ` heading with that stem (falling back to the timestamp
for both when the submission is empty, and for the stem alone when a title
kebab-cases to nothing), and `unique_stem` walks the `stem`, `stem-2`, … series
so a new note never overwrites one already there. The thin impure `create`
ensures `capture/`, resolves the free name against the directory, and writes
the file. The TUI seam is `App::open_capture_note_input` /
`App::submit_capture_note` (`tui/app_actions/capture_note.rs`), which writes
the note, refreshes the brain directory, and hands the path back to the
handler's one-line `open_selection` spawn.

### `main_view.rs`
The app-level main-view axis: the `MainView` enum (`Tasks` / `BrainSearch` /
`Logs`),
`MainView::step` cycling, and the pure key-classifiers `ctrl_cycles_view`
(`Ctrl+H`/`Ctrl+L`), `ctrl_jumps_view` (`Ctrl+T`/`Ctrl+B`), and
`alt_opens_help` (`Alt+S`). Pure and unit-tested; the merged `tui` App applies
the results.

### `config.rs`
Typed view of the runtime knobs, deserialized from the shared config store
(see `settings/`). Fields: `daily_triage_name_pattern`, `linear_workspace`,
and `day_rollover_hour`; `linear_base_url()` interpolates the workspace slug
into the full issue-URL prefix. Missing file/fields fall back to defaults, and
keys read elsewhere (e.g. `agenda_dir`, `skills_auto_sync`, or brain-env values
in the separate `env.json`) are ignored here.

### `sync/`
The sync engine is the `brain-sync` crate, described above. `src/sync/v2/` is
Brain's side of it, and it is the only sync path a workspace on protocol 2
runs. This module keeps three kinds of code: the pieces both engines share,
the legacy `rclone bisync` engine that still serves a workspace pinned with
`"protocol": 1` and a rollback to an older Brain, and the cut-over
bookkeeping. The legacy part is retired with the legacy engine (plan M8).

| Group | Modules | Role |
| --- | --- | --- |
| Shared | `config.rs` (the `sync` block), `remote.rs` (`build_remote`: the B2 remote as `RCLONE_CONFIG_*` environment variables, never argv), `args.rs` (the default `EXCLUDES`), `skill_outputs.rs` (generated skill directories), `trigger.rs` (the detached-process recipe the runner is started with) | Protocol 2 imports these. |
| Shared | `identity/`, `setup/`, `csv_merge/remote_csvs.rs` | Remote workspace identity and `brain sync setup`. Setup checks the remote identity, binds the block, has the runner create or join the store, and classifies the remote task CSVs before it writes. |
| Shared | `csv_merge/` table shape and domain rules, `csv_sync::TASK_SCHEMA`, `counters.rs`, `conflicts/` (the name parser) | The table adapters parse task CSVs with the same table shape and domain rules, apply the id counter rules, and tidy the legacy conflict copies during migration. |
| Legacy | `run/` (the `rclone bisync` handoff), `csv_sync/` except `TASK_SCHEMA` (three-way merge and transport), `csv_merge/merge.rs`, `journal/` and `journal.rs`, `lock.rs`, `check_access.rs`, `check/`, `watch.rs`, `periodic.rs`, `freshness.rs`, `progress/`, `current.rs`, `follow.rs`, `verify.rs`, `command/` (the protocol 1 dispatch) | Only protocol 1 and rollback use these. Protocol 2 reaches `lock` and `journal` only through `v2::quiet`, which answers "not needed" for a v2 workspace. |

Dispatch happens in `src/command/sync.rs` and `src/command/dispatch.rs`. A
workspace on protocol 2 goes to `sync::v2::command`. Any other workspace goes
to the legacy `command/` path. `brain check` is routed the same way.

Two rules keep the legacy code from reaching protocol 2 work. The legacy
engine runs only when `Protocol::of` says so, and the shell starts none of the
legacy triggers (startup pull, periodic pull, legacy watcher) for a v2 workspace.
The `tests/sync_never_blocks.rs` guard keeps new code from naming the legacy
lock outside `src/sync/`.

`rclone` is an external command, not a Cargo crate. Protocol 2 starts one
`rclone rcd` daemon per workspace runner. The legacy engine runs
`rclone bisync` through `run/`. Neither is a startup gate: a missing `rclone`
stops only the sync that needs it.

### `sync/v2/`
Brain's side of the v2 engine. It teaches `brain-sync` about Brain's own
stores (the task tables, the project lists, the metadata documents), and it is
the only Brain code that talks to the engine. `Protocol::of(&SyncConfig)`
(`mod.rs`) selects the engine: `V2` exactly when the `sync` block says
`"protocol": 2`, `Legacy` otherwise.

- `config.rs` builds the engine's `EngineConfig` for one workspace. Its state
  directory is `WorkspacePaths::sync_v2_dir()` (`<workspace-cache>/sync-v2`).
  Its staging directory is `<state>/staging` when that is on the root's
  device, and `<root>/.brain-sync-staging` otherwise. The machine identity is
  `IOPlatformUUID` from `ioreg` on macOS (a failed read is an error, never a
  fall back to the cached UUID), `/etc/machine-id` on Linux, or a UUID created
  once under `~/.cache/brain/` elsewhere. The exclude list is the legacy
  `EXCLUDES` without the two conflict-copy patterns and the two task CSVs, plus
  each generated skill directory as `/<dir>/**`, plus the user's `exclude`.
  `max_size` is parsed as before, and files above 8 MiB are large.
- `remote.rs` builds the daemon's `DaemonSpec` from `sync::remote::build_remote`.
  The store's root is `<remote>/<v2_path>` (`BRAINCRYPT:<v2_path>` under crypt),
  with `v2_path` defaulting to `brain-sync-v2`. The legacy root sits beside it,
  and the downgrade uses both.
- `binding.rs` holds the pure rules for the `sync` block keys that bind a
  workspace. `bind` is setup's: `protocol` 2, `v2_path` kept or defaulted, and
  the store's exclude added once. `bind_ready` is the startup migration's: a
  complete block with no `protocol` key is bound, every complete block gains
  the exclude, and an explicit `protocol` of any value stays. `unbind` is the
  downgrade's: it removes `protocol` and `v2_path` and keeps the exclude.
- `client.rs` is what any Brain process does to the runner. `submit` records a
  request row in the ledger, then starts a detached runner when none is alive
  or the live one is exiting. `status`, `served_counts` and `follow` read the
  runner's rows. A request never waits for the runner, except when a caller
  follows it on purpose, as `brain sync` does.
- `runner.rs` is the hidden `brain sync __runner` command. It takes the
  election lock, or exits silently when another runner holds it. It starts the
  rclone daemon, chooses the migration mode and runs Brain's part of a genesis
  or a join, opens the engine with the table adapters, regenerates the project
  task lists, watches the root when `sync.watch` is on, and runs the engine's
  runner loop. It writes to Brain's log and never to stdout.
- `migrate/` is what a runner does before its engine's first pass. It raises
  the legacy remote manifest so an older Brain refuses the bucket. It chooses
  the mode: ordinary, resume, join, genesis or fresh. `genesis.rs` builds the
  store from the legacy tree, `join_base.rs` supplies the tables a join merges
  against, and `legacy_copies.rs` removes the legacy conflict copies that are
  identical to their originals. `report/` writes `migration-report.json`, and
  `manifest.rs` keeps the legacy manifest as it was before the most recent
  raise. See
  [sync-engine.md](sync-engine.md#migration).
- `table/` holds the table adapters the engine opens with. `csv.rs` adapts one
  task CSV, `metadata.rs` adapts `.METADATA.json` documents, `projects.rs`
  derives each project's `tasks` list, `rules.rs` applies the task store's
  domain rules before a write, and `owner.rs` is the task-store lock that
  every adapter write runs under. `atomic.rs` replaces a workspace file in one
  step. See [sync-engine.md](sync-engine.md#documents-and-adapters).
- `hooks/` is what Brain does about the paths the runner installed. A durable
  marker records that a skill re-render is due, and the runner's applied-path
  callback runs it after a settled pass, under the skills install lock only.
- `contact.rs` answers whether Brain may write its own portable files into a
  root that has not yet met the store. It waits for first contact, so a joining
  Mac never publishes defaults over the store's files. See
  [decisions.md](decisions.md).
- `quiet.rs` is the one question the rest of Brain may ask about sync and
  locks: whether the workspace needs a quiet root. A v2 workspace answers no,
  and every former user of the legacy workspace lock takes nothing and waits
  for nothing.
- `frontend.rs` is a frontend's hold on the runner. The TUI holds one while it
  is open, so the runner stays alive for the shell.
- `watch.rs` is the v2 watcher. It uses native file events, and it sends the
  changed paths to the runner as hints. The scheduler owns the debounce.
- `lease.rs` is editor protection: a `protect` lease per file, and the
  runner's check of each owner process. `command/protect.rs` writes the lease.
- `status.rs` formats `brain sync status`, and the phase lines of a request.
- `command/` is `brain sync` for a protocol 2 workspace. `sync.rs` submits
  `Sync`, `Publish` (for `--push`) or `Discover` (for `--pull`) and follows it.
  `status.rs`, `repair.rs`, `check.rs`, `setup.rs` and `protect.rs` serve the
  other commands. `conflicts/` lists conflicts from the read-only ledger and
  submits `Restore` and `Dismiss` requests. `narrate.rs` prints the phase lines.
  `brain sync` never becomes the runner. It only records a request, starts a
  runner when none is alive, and follows the request.
- The shell's sync behavior lives in `src/tui/sync_engine/`. It submits the
  open-time `Discover`, the post-receiver `Publish`, and the requests of the
  conflict overlay. It reads the runner's status for the footer, and it
  reloads the task tables when the apply generation rises.

### `migration/`

The explicit `brain workspace migrate` coordinator separates pure planning,
privacy-limited backup, durable journal, portable-user mapping, focused step
adapters, and final verification. Legacy, Prepared, Current, and
unsupported-newer states are explicit. The coordinator takes the UUID sync lock
before discovery, planning, or journal creation and retains it through the
complete rollout. Selection, acknowledgement, and the initial remote identity gate finish before journal creation. For a configured
workspace, the journaled final legacy sync runs first; the coordinator then
reloads portable config, users, and both assignment CSVs and reruns mapping
preflight before backup or portable mutation. `migration/mapping_prompt.rs`
holds the pure question text, the numbered member options, and the answer
interpretation, so the `/dev/tty` shell in `migration/users.rs` only reads and
writes lines. An answer that adopts an existing person for an assignment value
becomes an `AssignmentRewrites` entry that the coordinator hands to the
task-schema cutover. The journal lives at
`<workspace-cache>/migrations/multi-workspace-v1.json`; the retained backup
lives under `<workspace-cache>/migration-backups/` and contains only the
portable rollout inventory. The coordinator reuses existing sync, manifest,
users, task-schema, triage, and reindex transactions. Its first journaled step
is the final legacy semantic sync when sync is configured, so UUID task merge
identity never becomes authoritative first. If the remote is already current,
`migration/legacy_join.rs` replaces the ordinary legacy CSV lane with a
replayable, local-only `task_id` bridge. It validates both current remote CSVs,
preserves remote UUIDs on matching display IDs, and leaves local-only UUIDs for
the journaled local cutover. Before the step can complete, it also max-merges
both local counters with the fetched remote counters and floors them beyond the
exact joined task and habit display IDs. The bridge never publishes CSVs or
counters remotely. Task-schema migration and its
remote transition share the UUID sync lock. The transition publishes both
current CSVs, durably establishes both machine-local UUID baselines, and only
then publishes `tasks/SCHEMA.json`; all three paths are excluded from the
generic rclone lane. Every completed step is persisted atomically; rerun
validates the exact workspace UUID/root/plan and resumes the original backup
instead of starting another generation. While the journal exists, ordinary
sync and sync setup refuse at the lock boundary so an interrupted transition
must resume through `brain workspace migrate`. Final verification
checks registry and manifest identity, membership, task UUID and assignment
invariants, triage state, derived indexes, and remote identity before removing
the active journal. Every journaled failure is resume-only because remote
publication can complete before its step record becomes durable. The backup
remains machine-local and retained for forensic or coordinated recovery.

### `project/`
The PARA project record: `model` (the `.METADATA.json` schema, its validators,
and the README template), the mutations over it (`create`, `set`, `archive`,
`show`), and `scan` (every record under `projects/` and, when asked,
`archive/projects/`, read tolerantly through
`reindex::projects::parse_project_meta`, with `StatusCounts`, the open and
by-status tally), and `list` (the pure `--status` validation, filter, and
counts behind `brain project list`, whose shell is `command::project`; the
listing returns before the task-store lock the mutations take). Keyed on an explicit root; unknown metadata fields round-trip through a
serde flatten rather than being dropped. `show` composes the project's task list
with `tasks::scan::chronic` to answer whether every open task has gone quiet.

### `stats/`
The read-only workspace snapshot behind `brain stats`. `snapshot` holds the
pure counts and the assembly: `task_counts` and `habit_counts` count with the
views' own pieces (`View::selector`, `selector::matches`, `view::view_filter`,
and the default hide-done, hide-deferred visibility), so a count always equals
what the matching view lists, and `assemble` turns already-loaded tasks,
habits, project records, and file counts into the serializable `Snapshot`.
`files` holds the bounded walks: notes per bucket under `entry::hidden_below`'s
dotted-name rule, capped at `WALK_LIMIT` entries, and the in-basket counts.
`collect` in `mod.rs` is the thin loader (`tasks::task::{load_tasks,
load_habits}`, `project::scan::scan`, and the two walks). It takes no lock and
contacts no remote. The CLI is `cli/stats.rs`; the shell and the themed summary
are `command::stats`.

### `contacts/` and `clean.rs`
`contacts/` is the workspace's local contacts book: `model` (the CSV and id
allocation), `find` (staged resolution and search), `render` (the table). It is
keyed on an explicit root, so each workspace has its own book. `clean.rs` is the
byproduct sweep behind `brain clean` — a closed pattern list, a walk that never
enters `.git` or the agent registries, and a pure report.

### `tasks/`
Everything specific to the **tasks main view**, ported from the old `tasks`
crate under one namespace: `identity` (immutable UUIDs and deterministic
legacy identity), `schema` (a coordinator-only, backup-owning task-schema
migration helper split into canonical columns, path validation, pure transformation, and durable
transaction/recovery modules), `task` (CSV model, legacy-compatible load, and pure
assignment defaults/membership/UI visibility), `view` (sub-views +
`build_view`), `selector` (the view selector's date tokens), `due_phrase` (the one due-date
grammar `tasks add`, `set`, and `defer` share with the selector's weekday
names), `render` (task-card lines, chrome,
markdown), `shortcuts` (the help/footer catalogue), `complete` (native
task/habit completion), `chunk_family` (shared parsed session families, scoped
ambiguity validation, and gap-aware unfinished-successor selection), `agenda` (the section-preserving agenda-markdown sync
that every completion runs), `removal` (typed removal policies, pure planning
and external policy, dependency graph repair with scoped validation and numeric CSV-token ordering, pure batch
target resolution reusing completion's locator, owned read-only snapshots of
both CSVs and active/archived project metadata, and canonical SHA-256 plan
fingerprints through a secret-free integration snapshot, plus exact pipe-item
reference cleanup and pure changed-only project JSON after-images from those
same snapshots; consented execution, operation lifecycle, and private durable receipts),
`mutate` (remove/defer/touch/backlog/assign, plus
the chunk-family cascade), `backlog` (the review listing and the two silent
maintenance passes), `scan` (the chronic / stale-waiting / tracker-linked
reads), `rules` (the task automation lint and the task ↔ project link),
`habits` (habit defer and completed-occurrence retention), `streak` (named day
streaks), `triage_state` (whether this month's monthly pass has happened),
`triage_habits` (stable managed definitions,
marker-based mutation policy and complete purge), `store_transaction`
(shared owner-verified grouped replacement/recovery, split into orchestration,
artifact authentication, and journal modules),
`doctor` (health check), `plain` (`--no-tui` printer),
and `cli` (the tasks clap args, nested under `brain tasks`). Reuses the
crate-level `session` / `state` / `pty_pane` shared with the brain-search view.

The triage adapter retains its
schema-v2 journal at `.config/.brain-triage-habits-transaction.json` and its
original target allowlist. Removal uses schema v3 with explicit `task_removal`
policy at the selected UUID cache's `task-removal-transaction.json`; it permits
only the two task CSVs and active/archived project metadata or notes. Both
journals authenticate the selected workspace root and UUID, exact sibling
artifact names, relative paths, and symlink-free targets/artifacts, including
the derived rollback temporary. Every new group recovers legacy triage first,
then removal, under the same task-store owner. Prepared groups roll back;
Preparing groups clean up. Committed removal groups first publish their embedded
immutable commit receipt, then clean up. Legacy committed groups only clean up. After rollback has durably restored all originals, recovery republishes
Preparing before removing backups so interrupted cleanup is retryable. An
interrupted restore temporary is discarded and rebuilt from its retained
backup on retry. Forward publication remains Preparing → Prepared → Committed,
with before-image comparison and the existing file/directory fsync boundaries.

The removal service takes operation ownership before task ownership, recomputes
consent against the selected actor and workspace, and retains Prepared progress
before invoking the shared grouped engine. Its journal embeds a scoped commit
record so recovery can publish `task-removals/<operation-uuid>.commit.json`
without acquiring an operation lock. The grouped engine's immutable local commit
acknowledgement distinguishes a committed deletion from interrupted mutable
progress. That immutable receipt must be durable before the committed journal
can disappear. Progress uses a separate atomic
0600 JSON record under an operation-specific lock. Status only reads records;
preview acquires inspection ownership and refuses a pending known journal with
`recovery_required`, without reading a partially installed generation or writing
recovery changes. Apply/resume and ordinary canonical writers still recover.
Resume uses the current local date for uncommitted consent; completed resume
returns the original completed receipt without canonical writes. The existing
removal agenda adapter runs once after releasing task ownership. It passes the
plan's explicit removed/successor IDs to the pure batch synchronizer, which
rechecks successor eligibility from the current CSV snapshot and preserves
unrelated sections. `agenda/removal_io` returns separate stage-bearing derived
results; `agenda/removal_pdf` stages and validates a nonempty regular output on
the destination filesystem before atomically replacing an existing printable.
The ordinary completion `Outcome` contract remains unchanged. Downstream
warnings are saved in mutable progress before Complete, without changing the
immutable canonical receipt. LocalCommitted recovery retries an existing
printable even if Markdown is unchanged; Complete returns its saved receipt.
`command/tasks/mutate/remove/{mod,interactive,report}` implements explicit-batch
CLI validation, terminal consent, and redacted public reporting around these
services. Lifecycle commands call the saved-operation services directly, without
target resolution, the old single-target forwarding shim, or a task-owned Session.
The old forwarding shim and formatter remain test-only regression helpers.
The shell reloads the local date after consent and passes the displayed plan's
fingerprint to apply. Public envelopes serialize explicit safe fields rather
than the private plan or operation snapshots. A rendered exit carrier reaches
main without a duplicate diagnostic and preserves domain exit 2 versus
operational exit 1. Delegated task syntax is parsed before bootstrap/logging so
clap owns syntax errors; JSON removal disables mirrored verbose stdout from the
first log record and gates readiness/persona interaction without relaxing
readiness requirements. Operation status uses the existing read-only workspace bootstrap, skips verbose
log-file creation, selected readiness/actor repair and receiver startup, and never
recovers task journals, invokes adapters or writes operation/task data. Mandatory
machine and managed-skill compatibility migrations still precede that dispatch;
read-only operation observation does not make the whole process side-effect free.
Mutation-ready bootstrap still precedes apply/resume/abandon and dry-run dispatch.
All removal modes skip the startup PDF prerequisite gate; after a commit,
derived-output handling owns renderer failures.

`removal/external` coordinates persisted pending/unknown/succeeded actions under
operation ownership. Apply releases task ownership for preflight and cancel;
resume also releases it for status reconciliation. After all external actions
succeed, execute reacquires task ownership and revalidates the entire original
plan before using the same grouped local engine. Resume may reconcile unknown
history after local edits using unchanged integration semantics, then reacquires
task ownership to reject stale consent before any additional cancellation.
Abandon uses nonblocking operation ownership, refuses unknown external outcomes,
and preserves completed external history alongside the unchanged local rows.

Removal's `integration/config` validates the portable optional policy and the
UUID-pinned selected registry adapter map, then supplies a secret-free snapshot.
`integration/protocol` owns strict DTO matching and typed adapter errors.
`integration/process` coordinates nonblocking stdin and process polling;
`integration/process/capture` drains bounded stdout/stderr in a stoppable worker.
`integration/process/cleanup` bounds caller-side reaping by the same deadline
and transfers an unreaped child to a worker allocated before adapter spawn.
That worker owns eventual signal/reap retries and is never joined by invocation.
The only credential read occurs at invocation through the explicit OS environment
allowlist. Preview uses file metadata only. External execution records durable
progress, releases task ownership during adapter calls, and revalidates consent
before canonical commit.

`TaskStoreOwner::acquire` recovers both grouped journals before returning to a
native writer. Existing-owner entry points verify and recover without acquiring
again. Project create/set/archive retain ownership through derived reindex;
task reindex threads that same owner through managed-triage reconciliation.
On the legacy engine (protocol 1), the sync caller owns the sync lock first, then the task-store owner spans file
bisync (including project metadata), CSV merge, upload, and counter writes.
For offline migration, assignment preparation acquires and recovers ownership
before reading either CSV, then carries that same owner with its prepared
config/users into execution. Mapping failures still precede journal creation.
Configured migration prepares only after its final legacy sync. Both paths
retain the owner through schema conversion, triage, reindex, repair, and
publication.
`tasks/schema/ownership.rs` separates inactive path-only fixture entry points
from native workspace-owned migration. The habits HTTP completion path also
carries the resolved workspace into acquisition and recovery.

Native task command runners accept explicit `WorkspaceContext` and
`ActorContext`; they never re-resolve a global root. Shared CSV mutation code
normalizes legacy `assignee` headers to `assigned_to` before any write.
New task and habit rows carry UUIDv4 identity; completion and edits preserve
it, while a spawned habit occurrence gets a new UUID and retains assignment
and `system_key`. The schema helper requires the rollout coordinator to state
that the last legacy semantic sync is complete or not configured. It takes an
existing durable machine-local backup base plus a backup directory beneath
that base; the destination must resolve disjoint from the workspace tree. The
helper creates each missing descendant one component at a time and syncs every
actual parent, including partially created chains found on retry. Every
permanent backup entry and transaction artifact is file-synced and
parent-directory-synced before live replacement. A durable
prepared/committed journal makes failure or interruption between replacements
recoverable; retry rolls a prepared generation back before migrating, or
finishes committed cleanup. Only explicit `brain workspace migrate` invokes
it. Legacy CSVs keep `task_id` as their first sync key until that coordinated
migration runs. After migration, `sync/csv_merge/` owns
name-aligned UUID merge (`table` + `merge`), deterministic mutable display-ID
allocation (`reconcile`), and dependency/project reverse-link rewriting
(`relationships`). `csv_sync/operation.rs` fetches and validates the remote
schema marker, then preflights the matching local manifest and every
base, local, and remote task/habit table as one operation before any write;
`csv_sync/metadata.rs` stages project metadata and republishes every
authoritative metadata file so retries heal partial remote publication.
`csv_sync/transport.rs` is the rclone-facing adapter that batches staging,
downloads, and publication. Downloads remain scoped to remote `tasks/`, while
upload staging preserves workspace-relative CSV and project metadata paths and
publishes against the remote workspace root; the parent retains merge policy and setup
classification.
Its publication result distinguishes local filesystem failures from remote
transport failures so command diagnostics identify the failing boundary.
`counters` consumes display-ID floors from the reconciled tables only after
that operation succeeds. Ordinary sync never activates the migration helper.

`agenda/` follows the crate's pure/impure split. The decision is pure and
filesystem-free: `doc` splits an agenda into a preamble plus `## ` sections and
reassembles it byte-for-byte, `lines` edits one section body (drop-by-id,
renumber, chunk swap), `derive` rebuilds the CSV-derived snapshot sections, and
`sync` composes them into one fallible `sync_markdown(text, id, action, snapshot, today)`.
Completion and agenda share `chunk_family` resolution by base title, original
session total, and project. Duplicate positions across the full family and
same-title dependency edges crossing family keys return `ambiguous_chunk_family`.
Completion propagates that error before writing CSVs; the agenda shell logs it
and leaves the markdown unchanged. The resolver chooses the lowest surviving
unfinished index above the anchor, including when sessions have been removed.
`io` is the thin shell: it resolves the day's targets from `agenda_markdown_dir`,
`agenda_dir`, and `markdown_to_pdf_path`, reads and writes the file, and
regenerates the printable only when one already exists. Both explicit rendering
and automatic regeneration pass `--agenda --compact` to preserve compact page density.
Resolution is keyed on
`(RegistryStore, WorkspaceContext)` rather than a `CommandContext`, so the HTTP
habits route — a real mutation surface holding a verified workspace and its
registry, but no command context — can sync like every other path. Every failure there is
logged and swallowed — the CSVs are committed before the sync runs, so the
agenda can never fail a completion. `complete::complete_and_sync_agenda` is the
one native entry point (CLI and tasks view alike);
`complete::complete_in_workspace_without_agenda_sync` exists only for callers
that own agenda handling themselves. `brain tasks sync-agenda` exposes the same
code to external mutators, so the bundled `/todo` scripts shell out to it
instead of carrying a second implementation.

App construction reconciles managed triage state before loading its final task
and habit vectors. Task reindex does the same before generic Python rules and
retention cleanup. Explicit sync repair reconciles only after a clean repair
outcome; ordinary sync does not gain a second policy branch.

### `tui/` (the merged shell)
The persistent shell, built from the ported tasks `tui/` and extended with the
main-view axis. `App` is an eight-field composition root:

```text
TuiRuntime (process lifetime)
└── App (cross-feature mediator)
    ├── AppContext       immutable command, workspace, config, frontend, and path identity
    ├── TasksState       task materialization, filtering, selection, and logical day
    ├── BrainPanelState  controllers, tabs, actors, interactive-session state,
    │                    and skill/receiver sessions
    ├── ShellState       main view, focus, layout, search, logs, and selected tab
    ├── Overlay          the one active cross-feature modal
    ├── AppServices      runners, state DB, session store, receiver intent refresh,
    │                    sync effects, the v2 sync engine with its lease, and
    │                    bounded attachment staging
    ├── StatusState      triage gate, live toggle, messages, the receiver and
    │                    sync standing warnings, and sync status
    └── ReceiverRuntime  enabled intent, freshness gate, and durable-run handle
```

The context is replaced as a complete immutable snapshot when portable config
is refreshed. It never owns the mutable triage or task materialization days:
`StatusState` and `TasksState` own those values respectively. `AppServices`
exposes semantic effects instead of one getter per injected object, and
`BrainPanelState` keeps every frontend behind `AgentController`. Installing a
main controller derives the completion actor from that controller, so the live
controller and its response-validation identity cannot diverge. Skill-session
tab identities advance monotonically with checked exhaustion; a rejected tab
does not mutate the tab collection or counter and its launched controller is
shut down. Receiver-tab insertion additionally rejects and shuts down a second
simultaneous receiver controller before it can mutate tab state.

`Overlay` remains a top-level field because it mediates mutually exclusive
modals spanning tasks, search, status, and the brain panel. `ReceiverRuntime`
also remains top-level because it holds receiver intent, freshness, and the one
durable run across ticks. The injected receiver intent refresher is a
cross-feature server-control effect owned behind `AppServices`; App invokes its
semantic receiver-action operation without obtaining the adapter. Cross-feature
launch, database, receiver lifecycle, task refresh, and focus changes remain App
operations; neither focused owner receives the whole App.
Immutable context and brain queries are consumed through their focused owners
instead of being mirrored as App accessors. App methods remain only where an
operation actually coordinates multiple owners.

`TasksState`
owns task/habit source rows, view materialization, assignment and query
filtering, selection, notes expansion, rendered body lines, and viewport
layout. `ShellState` owns the active main view, panel focus and side, the brain
panel's hit-test rectangle, the embedded brain-directory `picker::App` and
`tree::TreeView` plus which of the two `BrainDirView` is showing, the
logs view, and the selected brain-tab identity. Both expose semantic
transitions and purpose-specific results rather than their internal field
representation. Task link selection, managed-task removal validation, and
daily-triage matching stay inside `TasksState`; they return owned effect plans
or decisions for `App` to execute. The task renderer consumes a narrow,
iterator-backed panel model whose storage remains private to the aggregate.
Advancing the task aggregate's logical
day rematerializes its date-relative view immediately from its owned rows, so
a later CSV reload failure cannot leave the new date paired with an old body.
Task fuzzy matching lives under `state/tasks/filter.rs`. Immutable
workspace/runtime identity lives in `AppContext`; agent and skill-session
controller state lives in `BrainPanelState`; injected runners, the state DB,
and sync effects live in `AppServices`; and transient status lives in
`StatusState`. Cross-feature coordination remains on `App`. `App` also owns
exactly one `overlay: Option<Overlay>`. The data-bearing variants cover the
command palette (which also backs the task actions modal), the task and entry
target pickers, brain input, session rename picker, manual-session rename input,
task confirmation, search confirmation, link picker, assignee filter, help, and
sync log. This makes simultaneous modals
unrepresentable; `overlay/mod.rs` owns the pure open, replace, route, and close
transitions. Input routing and drawing exhaustively match that same enum, so no
boolean precedence model can disagree with what is visible. The task
aggregate's assignment context carries the effective
actor, portable-member rows, and the one-person/shared visibility decision.
`TasksState` also owns the process-scoped assignee filter; its captive member
picker remains overlay state. Startup validates `--assigned-to` against the
assignment context and seeds the task state; view materialization retains the
complete base set so
body rebuilding can switch members or clear to all before fuzzy matching. Plain
output instead applies assignment as a final render filter. Header composition
renders assignment only from the focused task panel model, while non-assignment CLI
filters remain in the static chip row. The context's
detail mode controls task-card rendering, and its create, reassign, and filter
flags independently gate their palette rows. A missing portable registry uses
a one-actor compatibility context with hidden assignment controls.
`event_loop` routes keys in the precedence documented in
[keybindings.md](keybindings.md): unconditional `Ctrl+Q` quit → captive modal
→ panel and app-level accelerators → brain panel (forward bytes) → active main
view (`handlers` for tasks; for the brain-directory view, `search_view` or
`tree_view` depending on which sub-view `ShellState::brain_dir_view` reports).
`draw` renders the active main view in the main
panel and the brain panel beside it (`ShellState::panel_side`). The task
renderer accepts `&mut TasksState` plus a small cross-feature chrome context;
the log handler accepts `&mut ShellState`, and task-search handling accepts
`&mut TasksState`. Shell search input mutates the embedded picker locally and
returns a closed `BrainDirEffect` for file, overlay, or refresh work that `App`
must coordinate. The brain renderer accepts a `BrainPanelContext` assembled by
the top-level mediator from display values and the active controller; it never
receives `App`. The logs renderer accepts only the selected `LogsView`. Overlays span that composed shell; the
search confirmation stays centered inside the search `main_area`, matching the
picker's pre-shell render.
`search_view.rs` is the brain-directory view's search-sub-view handler (its
picker nav, in-place open, and the search-specific variants of the shell
overlay); `tree_view.rs` is the same glue for the tree sub-view, with the pure
decision in `tree::input`. Both sub-views return the **same** `BrainDirEffect`
enum — `Open`, `Reveal`, PDF, delete, refresh, palette, and quit are shared
rather than duplicated into a parallel `TreeEffect`, and the tree adds
`Explore`, `OpenExplorer`, `ToggleHiddenFiles`, `BackToSearch`, and `Reroot`
to it — so one applier
(`apply_search_view_effect`) serves the whole main view. Four paths re-walk,
all because they widen past the entries the picker holds: a re-root, an
`Explore` whose target the current scope does not contain (which
`ShellState::scope_covers` decides and only the palette's every-bucket target
picker can produce), `OpenExplorer` (rooted at the brain root, so it needs
every bucket), and any rebuild while the tree is showing hidden files, which
`App::restore_hidden_rows` does after the picker-fed resync because the
picker's entry set holds no dotted names. `OpenExplorer` and
`ToggleHiddenFiles` are applied by running the matching `GlobalAction`, so the
key and the palette row are the same code. A palette rescope feeds both sub-views the way a refresh
does (`search_rescope` → `replace_search_entries` + `rescope_tree`). The remaining
submodules (`handlers`, `keymap`, `palette`, `modals`, `links`, `draw_*`,
`app_*`, `shell`) are the tasks view's. The assignee picker has its own
`draw_assignee` module so the shared-workspace overlay stays separate from the
general confirm, link, and brain-input modal renderer.

The larger submodules are directories split by concern: `runtime/`
(`mod.rs` for the process owner, `tick.rs` for recurring coordination,
`shutdown.rs` for lifecycle order, and `terminal.rs` for the RAII terminal
owner), `action/` (the closed
`GlobalAction` enum), `handlers/`
(`overlay`/`tasks_view`/`input`), `event_loop/` (`setup`/`modal_route`/`run`),
`draw/` (`tasks_panel`/`brain_panel`/`layout`, with the `draw` entry in
`draw/mod.rs`), `state/`
(`context`/`tasks`/`brain`/`shell`/`services`/`status`), `palette/`
(`model`/`command`/`state`), `app_state/` (`construct`/`view`), `app_actions/`
(`commands`/`receiver`/`triage`, with pure triage policy in
`triage/decision.rs`), `app_brain/` (`launch`/`lifecycle` plus receiver
`dispatch`/`active`/`artifact`/`reply` coordinators and focused tests), and
`tests/` (split by
area). `BrainPanelState` owns the main persistent controller, while
`app_brain/` coordinates isolated receiver dispatch and terminal delivery;
`app_brain/launch/session.rs` owns Main selection, single-boundary prompt
queueing (`MainRequestQueue`), and readiness-gated draining
(`App::drain_main_requests`). `PendingLaunchTable` (owned by
`BrainPanelState`) tracks explicit per-generation `MainReadiness`
(`NotRequired`, `Pending { generation, before_first_turn }`,
`Ready { generation }`, `Failed { generation }`) derived from
`launch_ready_before_first_turn(kind)`: pre-turn-ready launches
(Claude and pi) hold all queued prompts until verified
`0600` `lifecycle/ready`, while first-turn-ready launches (Codex) allow only the
first queued prompt before `lifecycle/ready` and
re-check `should_wait_for_main_readiness()` on every iteration of the drain
loop so follow-ups wait until `lifecycle/ready` arrives.
`App::poll_pending_launches()` drains queued Main requests immediately on
`ReadinessState::Ready`, and on `ReadinessState::TimedOut` or
`ReadinessState::ExitedBeforeReady` marks the generation failed, discards
unsent `main_requests` with a visible count flash, settles a concurrent
concrete exit once without double-reporting, and surfaces the typed
`AbsentEvent` remedy via `AgentError::Frontend`.
`app_manual_session/launch.rs` owns shared Main/Additional preparation and
saved-mapping lookup. `app_manual_session/issued.rs` coordinates exact
registration or claim and the shared issued worker; result collection adopts
only the matching admission and retains failed or canceled controllers for
checked cleanup. `app_brain/launch.rs` retains the capability-plan
and controller-construction seams used by the launch coordinator.
`BrainPanelState` delegates its shared additional-tab collection to
`state/brain/sessions.rs`. Manual sessions, skill sessions, and receiver runs
retain distinct metadata variants, but use one lifetime-monotonic `SessionTabId` allocator,
controller store, title order, and shutdown pass. Checked allocation exhaustion
shuts down the rejected controller before returning and leaves both the
collection and counter unchanged. Main remains a dedicated optional controller slot projected first in
`AdmissionRegistry` whenever admitted.
Manual metadata holds a durable `ManualSessionId` and the native ID used for
resume, when present; the tab collection does not persist either value.
`BrainPanelState::all_open_session_rows()` projects every open non-Main tab
(Additional Manual, Skill, and Receiver) as `SessionPaletteEntry { id: SessionTabId, title, slot: Option<usize> }` with 1-based projected slot hints for
`GlobalAction::ShowSessionTab(id)`, while Main is projected by the static
contextual `GlobalAction::ShowMainBrainSession` row (`Focus Main` /
`Reopen Main`); manual-only queries exclude Skill and Receiver. Every kind-specific removal checks the
stable handle/ID and metadata variant before removing a tab or shutting down
its controller.
The focused `sessions/{manual,skill,receiver}.rs` children own each kind's
operations; `brain/receiver.rs` keeps the receiver-facing state facade separate.
`app_brain_tab.rs` owns shared observation and
keyboard navigation; `app_skill_session/` retains skill completion signals and
configured-skill lifecycle. `BrainPanelState` exposes background-only receiver
insertion, observation, controller access, and removal. It rejects and shuts
down a second simultaneous receiver controller before insertion, so one
workspace process cannot own more than one live receiver run.

The optional panel projects its tabs strictly from `AdmissionRegistry`: Main
(`Brain`) renders first only when admitted, followed by Additional Manual,
Skill, and Receiver tabs in stable admission order; when zero sessions are
admitted, the panel hides and the active main view expands to full width.
Background receiver admission and terminal removal always preserve keyboard
focus, active main view, modals/filters/scroll, and any existing tab selection:
when admitted into an empty (hidden) panel, `reconcile_brain_after_change` opens
the split on the saved side and selects the receiver as the sole visible tab
while keeping keyboard focus on the main view, and terminal removal of a sole
receiver collapses the panel back to full width. The
`Overlay` owner and transitions live in
`overlay/mod.rs`. The per-variant state
structs (`ConfirmState`, `BrainInputState`,
`SessionRenamePickerState`, `SessionClosePickerState`,
`ManualSessionRenameState`, `HelpState`,
`SyncLogState`, `LinkPickerState`, `AssigneeFilterState`, and the confirm enums)
live in `modal_state.rs` with
`pub(super)` fields, while the palette and target-picker states live in
`palette/`; shared panel and tab types live in
`model.rs`, while `mod.rs` keeps only the coordinating eight-field `App` type,
narrow shell entry exports, and module wiring. Receiver representation is
private to `receiver/runtime.rs` and its focused sync child.

`handlers/overlay.rs` routes the captive all-session Rename and Close pickers,
then routes the Additional Manual title input through
`ManualSessionName::parse` against Main and the other open manual titles. The
Rename picker puts actionable Additional Manual rows before disabled Main,
Skill, and Receiver rows. The Close picker lists every admitted session in
projected order (preselecting the active tab) followed by any waiting skill
requests without slot numbers; every row is closeable, and Receiver rows carry
`RECEIVER_CLOSE_WARNING` ("Cancel this request and notify the sender if
unanswered"). Both `Ctrl+X` and the Close picker dispatch a typed `CloseTarget`
(`Tab(SessionHandle)` or `Waiting(u64)`) through
`App::close_session_target` (`src/tui/app_actions/sessions.rs`), which
revalidates the captured handle before ending Main into reservation, removing
an Additional manual session, retiring a Skill/waiting request, or atomically
canceling a Receiver job. Rename errors remain in the overlay; successful
submission updates the scoped durable mapping and the live tab title. The
rounded, cyan-accent renderers live under `draw_modals/`.
Manual launch, persistence, and close failures use `StatusState`'s persistent
error slot. `draw/error.rs` reserves a wrapped, themed banner below both panels
and any modal, so every main view can display the failure. Ordinary flash
clearing and focus changes leave it intact. After captive modal routing, Esc
dismisses that error before any panel receives the key.

`receiver/planning.rs` owns the frontend-neutral durable job plus
conversation to `SessionPlan` and initial-prompt decision without owning tab,
claim, or coordinator state. The runtime receives sync observations and never
reads journals, files, or process state or launches sync children. Cross-feature
work that touches the brain aggregate, task reloads, sync processes, response
files, or provider delivery remains in the existing App coordinators.
`status_warning.rs` validates receiver
phone configuration and renders persistent warning content independently from
the transient palette flash.

`tui/mod.rs` is the composition boundary, not a shared name hub. It declares
the module tree, owns `App`, and exposes only the narrow shell entry types used
by the command layer. Child modules import production dependencies from their
declaring owner modules with explicit names. They do not inherit sibling names
through `use super::*`, import the TUI root as a wildcard, or rely on wildcard
child re-exports. This keeps a dependency change visible at the consumer and
prevents an unrelated owner from becoming an accidental public surface.

### Startup and shutdown (`TuiRuntime`)

`run_tui()` only starts `TuiRuntime`, runs it, and requests orderly shutdown.
The runtime's named builder stages acquire the workspace UUID singleton,
refresh hooks and skills, register the live TUI lock, and hand off the startup
guard. The `Ownership` acquisition stage then records the TUI ID, workspace,
version, PID/start time, and exact live-lock name before the `ServerLease` stage
completes its bounded connect/elect/register handshake with the machine-wide
server and starts its heartbeat worker. A missing or damaged original ownership
record refuses startup before the server lease or terminal is acquired.
`runtime::ownership::complete_startup` retires the registration if any later
startup stage fails, after that stage has unwound its acquired resources. The
handshake retries only stale or missing generations, while authoritative
workspace rejection ends startup. A protocol-version mismatch remains pinned
to that live generation within the same bounded budget; the client does not
enter election or change lease state while it remains live. At the deadline,
startup returns a restart diagnostic. If the old generation exits first,
election and registration continue normally. Startup next resolves assignment state, acquires
the terminal, opens the state DB, builds the brain-search picker
(`build_search`), and assembles
one internal `AppInit` request. `App::new(AppInit)` initializes the
lifetime-free shell model from that owned request.

`AppServices` starts `app_ownership::OwnershipWork` with the same `Ownership`
handle as the controllers and the workspace DB. A worker first recovers this
workspace with `StopIdentified`, asking only the proven leftover agent's guard
to stop it. A second pass uses `ClearStopped` across the machine and never stops
another workspace's agent. Saved and newly requested manual/skill tabs prepare
in parallel and remain **Starting…** until recovery and its follow-on workspace
lock-reaping worker finish. Receiver dispatch waits before claiming ordinary or
recovery work; already pending receiver probes/preparations keep their exact
state and cleanup custody while the record is unusable.

`app_ownership::status` runs the palette's receiver status query on a worker,
including its boot lookup, ownership reads, and generation-bound registration
lookup. The event loop polls one active reader and retains at most one newer
request. A key, another global action, or an intent refresh cancels the old result;
neither its flash nor its enabled flag can then be applied. Read-only work already
running may finish, but a canceled queued request never starts.

`ownership::updates` defers title mirroring and interactive Main reservation
release to that same maintenance worker. The UI captures the controller's launch
nonce before enqueueing. Main's existing retirement payload, including retries
and refused-stop completion, preserves the nonce through controller disposal and
into its transient reservation. The worker never substitutes a later row with the
same instance. It reads the targeted row, then compares its full contents and
revision and checks supersession inside the checked write transaction. Its queue
mutex is never held during record I/O. Final ordered leave drains queued updates.

The first maintenance runs after recovery, then every 30 seconds; a recovered
server heartbeat requests the next check immediately. A queued abandonment, title update, or reservation release
wakes the existing worker on the next tick, even before that periodic deadline.
If custody remains after a drain, retries wait one second after completion. The UI only snapshots
launch identity/path metadata and polls bounded channels. The maintenance worker
calls `Ownership::maintain` with a receipt-reader callback, so the service captures
its owned launch snapshot before the private receipt is read. `WatchedLaunch`
requires schema 1, the exact TUI/nonce/frontend/session identity and the hook's
positive captured revision. It never substitutes today's record revision.
Only a matching current revision can settle interrupted binding; the pass then
clears proven-stopped machine-wide claims. After successful maintenance, the
worker opens the current workspace database and reaps dead locks using that
TUI's ownership handle. Palette clearance does the same before reporting
success. Saved manual preparation reaps after taking the machine claim and
before handing off to the workspace claim. This also covers an external
`brain server release`, which clears the machine claim independently.
Refusal judgment reaps after a `LeftBehind` or `FreeNow` verdict, before
rechecking the original refusal publication and binding receipt. Process probes,
guard stop waits, receipt reads, and workspace reaping stay off the event loop.
Workspace lock worker diagnostics record the operation and distinguish failure
to open the workspace database from failure to reap its locks. The diagnostic
contains only those fixed values, including during startup recovery.

A lost file is detected by the fast identity check before receiver starts; a
damaged record is detected by checked claims or maintenance. Maintenance reports
the lost/damaged diagnostic once and gates new work. A later busy check retains
known damage until a successful check proves the record usable. Existing agents and answer
delivery continue. Workspace reaping can fail after successful machine
maintenance. That failure reports a workspace error and leaves the machine
record usable. No record is recreated for that boot. `state::protection`
keeps a dead-PID session lock or receiver cleanup registration while another
TUI's conversation/instance remains protected, including unreadable records.

Before opening the state DB, `TerminalSession::acquire` opens `/dev/tty`, builds
the ratatui terminal, and records raw mode, alternate screen, mouse capture,
mouse-motion adjustment, optional keyboard enhancement, and cursor-restoration
ownership in one guard. A later startup or event-loop error therefore restores
the terminal through the same path as an orderly return. Acquisition failure
rolls back every mode that may already have been enabled. Explicit restoration
is idempotent. An optional keyboard-pop failure is logged and retained for a
best-effort retry without replacing an event-loop or required-cleanup result;
`Drop` retries every remaining capability and logs required cleanup failure
without panicking.
The constructor derives its retained root and state-DB path from that context;
callers cannot supply competing workspace paths. The builder loads ordered
manual-session mappings for the immutable interactive scope into `AppInit`.
Unless `--no-manual-sessions` suppresses startup restore for that run,
`restore_manual_sessions()` launches Main first, then Additional records in
position order, through the common `app_manual_session/launch.rs` pipeline and
`AgentController`. Claude
validates that a transcript holds a real conversation no live process is still
in, Codex validates its exact on-disk rollout, and pi validates its exact session file on
disk. Before replacing an ineligible saved ID, the manual launch worker asks
`AgentController::check_fresh_fallback` about that exact conversation. This
read-only check repeats if the owner changes during a process probe. It keeps
the mapping on an open or protected conversation, allows this TUI's reserved
Main, and leaves the atomic launch claim to `Preparation::begin`.
Startup focus follows `default_tui_view` (keeping the
resolved main view usable until Main is admitted; under `tasks`/`brain_dir`
focus stays on the main view so `j`/`k` work at once). The sync-services
stage then wires a detached pull-biased startup sync and retains the optional
watcher and periodic puller. The runtime owns the `App`, `TerminalSession`,
workspace singleton, heartbeat worker, watcher, periodic puller, and App state.
`BrainPanelState` owns Main's durable manual ID independently of its controller.
Manual launch preparation in `app_manual_session/launch.rs` hands its result to
`issued.rs` for final registration, background spawn and checked attachment.
Manual close, reservation retirement, and recurring exits live in
`app_manual_session/{lifecycle,manual_set,pending,retire}.rs`;
`restore.rs` owns ordered restoration and exact lock release. Explicit close or
a normal established Main exit retires Main into `MainHistoryState::Reserved`
(retaining its native `locked_pid` until TUI quit without auto-relaunching) and
collapses the panel to full width when Main was the last admitted tab.
The shared `app_brain/launch/arrival.rs::SessionStartup` state requires a live
observation beyond startup grace before declaring a generation established.
A fresh or ambiguous generation dying before that closes the failed tab after
safe cleanup, preserves its saved mapping, and records retry metadata in
`FailedSessionRegistry` without repeated launches. Failed shutdowns or
transient SQLite retirement errors keep the tab in `AdmissionPhase::Closing`
and retain deferred retirement state (`deferred_main_retire` /
`deferred_additional_retires` plus `RetainedFailedController`) for bounded
per-tick retry via `drain_retained_failed_controllers()` (checking locks via
`locked_session_for_instance_checked` so transient DB errors never downgrade
bound Main to `ClosedUnbound`). Additional close removes
only its mapping; shell shutdown calls `release_manual_session_locks()` only
for confirmed stopped owned sessions after controller shutdown and preserves
saved mappings.

An explicit open can reach an attached Main after its child has exited.
If `shutdown_interactive` returns `Ok(false)`, `app_manual_session/retire.rs`
keeps that one request with the retiring admission. The retained-controller
drain checks the original lease nonce and the Closing handle, including its
generation. Only confirmed shutdown and successful workspace retirement let
`app_brain/launch/session.rs` start the requested Main through the ordinary
manual launch path. The original navigation revision determines whether to
select it. An intervening Close, quit, or cleanup error cancels the request
while cleanup continues. A workspace grant-revocation error remains an error
even when the machine record is busy on that same stop attempt. The controller
marks cleanup pending and retains its bundle and lease, but only contention
without an earlier grant error can return `Ok(false)` and defer an open.

From successful server registration through final runtime assembly, one partial-
startup owner retains the heartbeat lease. Assignment
resolution, terminal acquisition, DB/config/model construction, initial-panel
launch, startup workers, and the lifecycle-completeness check all run inside that
boundary. Any fallible return therefore unwinds its newer resources and
unregisters the server lease.

One runtime tick first polls ownership recovery and maintenance, then coordinates
the established order: settle manual-session exits
and drain retained/deferred retirement cleanups (retire Main into reservation,
close an established Additional session, or close a failed startup into
`FailedSessionRegistry`) and refresh tasks if needed, drain heartbeat/server-health events and tell the
receiver whether the server has this TUI, tick skill sessions, tick the receiver, poll sync status and conditionally refresh tasks,
then poll the triage gate and conditionally refresh tasks. Manual refresh has a
second explicit order: advance the logical day, reload tasks, check triage only
after a day rollover, then report the refresh. The terminal loop itself contains
only runtime tick, draw, terminal poll/read, and one application update call.

Orderly shutdown is idempotent. `StopIngress` comes first: the server sends this
TUI no more messages, but the lease stays and the heartbeat worker keeps
renewing it. Then the receiver runtime and all agent controllers shut down,
exact manual-session locks are released, and `LeaveOwnership` runs. Leaving
releases reserved Main claims and removes the idle TUI row; unresolved launches
remain recorded and contribute to the shutdown error. Only then does the worker
stop and attempt the bounded unregister, so an agent can report a completion
until it has stopped. The periodic puller, the watcher and the sync lease follow,
and the terminal is restored last. A missing server is logged and stops nothing:
no message can arrive without one. From `StopIngress` on, the worker never looks
for another server. If it was already electing one, it tells that server to send
no messages. The singleton remains held until the runtime itself is
dropped, after every owned resource has completed its orderly teardown. `Drop`
reuses the same sequence as a best-effort fallback and logs restoration errors
without panicking. Agent-controller and session-lock teardown failures are also
logged instead of discarded. The final accepted unregister stops the shared process. No
exit sync exists. The **daily-triage nudge**
is coupled to that startup sync: when a configured startup sync is pending, the
runtime does *not* run the check immediately. It captures the sync journal's latest
clean downstream row ID, kicks the sync, and calls `App::arm_triage_gate`
(deferral, no modal). The recurring tick coordinator then calls
`App::tick_triage_gate`.
Once a newer clean pull/both/resync row appears, it strictly reloads portable
config, reconciles managed policy under the workspace task-store owner, reloads
both synced CSVs, and evaluates the live process-scoped alert state. Palette
re-enable while this gate is armed defers its check to that refreshed state;
the gate does not cache the launch-time alert value. If another overlay owns
the exclusive slot after refresh, the gate retains only the refreshed alert
decision and retries delivery after that overlay closes; it does not reload or
reconcile the sync twice. Reload or
reconciliation errors are logged and shown in the TUI rather than discarded,
so the modal reflects post-sync completion state (pure `triage_gate_resolved`
decides resolution). `enable_daily_triage_check=false` disables only the final alert;
the same gate still performs the strict config, managed-policy, and task-table
refresh. With no startup sync, the check runs immediately as before.

The sync-services stage calls `App::start_sync_routing`
(`tui/sync_engine/follow.rs`, M7.6 B2). It derives the workspace's
`SyncMode` (`Off`, `Legacy` or `Engine`; `SyncMode::of` in
`tui/sync_engine/mode.rs`, `Engine` exactly when `sync::v2::engine_active`)
and runs the pure planner `mode::plan` from `Routing::Steady(Off)` with
`startup` set; the app applies its `Change`s. `StartLegacy` defers the nudge
on the sync journal and leaves a `LegacyRequest::Start` that the runtime
applies through `tui/runtime/legacy.rs`, which owns the watcher and
periodic-puller handles and spawns the pull. `tick_sync_status` runs the
same planner mid-session: it re-reads the binding at most every 500 ms
through the injectable `SyncModeSource` (`tui/sync_engine/source.rs`;
`RegistrySyncModeSource` stats the machine registry, re-reads the
workspace's `sync` block only when its modification time, size or inode
changed, and gives no answer when it cannot read, parse or find it).
`TuiRuntime::tick` applies the `LegacyRequest` the app left, right after
`tick::tick`, then `LegacyServices::settle`: the watcher, whose build
scans the whole root on macOS, is built on a helper thread
(`LegacyStarts::watcher`) and installed by the first tick after it is
ready; a stop before then drops the channel, which stops the late watcher.
Leaving either engine goes through `Routing::Draining { outgoing, then }`.
Leaving the legacy engine stops the watcher and puller
(`LegacyRequest::Stop`) and releases the receiver wait; leaving the engine
releases the lease, clears the engine's footer slots and any engine
freshness request, and calls the `SyncEngine`'s `ask_stop`
(`v2::client::ask_stop`: one `Stop` request, no wait). While draining,
`tick_sync_status` makes one read-only check of the outgoing engine per poll
(the v2 status's runner, or the legacy `live_sync_state`), shows
`Outgoing::notice` in the footer, `run_sync_now` flashes it, receiver
freshness completes on local state and the answer cleanup starts no sync;
`then` starts on the first poll that shows the outgoing engine gone, and a
new target replaces `then`. `StartEngine` mid-session calls
`App::engage_sync_engine` and moves a daily-triage gate still waiting on
the journal to `TriageGateBasis::Engine`; at startup it calls
`App::start_sync_engine` (`tui/sync_engine/app.rs`), which engages the
engine and arms the gate on `TriageGateBasis::Engine`. Engaging drops any
legacy receiver gate (`ReceiverRuntime::disarm_sync_gate`) and takes a
`v2::frontend::Lease` through the injectable `SyncEngine` in `AppServices`
(`tui/sync_engine/mod.rs`, `SystemSyncEngine` in production). One private
`SyncEngineService` field (`tui/state/services/sync_engine.rs`) owns the
engine, the routing and the held lease together, so a lease never outlives
or bypasses the engine that issued it. Engaging then submits one
`Discover`. No legacy
watcher, periodic puller or detached pull starts; the runner owns them. The
`ReleaseSyncLease` shutdown stage drops the lease and starts nothing. Because
`submit`, `status` and `conflicts` return at once, the UI thread calls them
directly: `tick_sync_status` reads the status at most every 500 ms and feeds
the pure `tui/sync_engine/view.rs` (`footer` for the activity and warning
slots, `reload_due` from two apply generations, `triage_gate_open` from the
elapsed time, the arm time and a `Status`), and "Sync brain now" submits
`Sync`. The "Show sync status" modal renders `v2::status::render` as plain
text. "Review sync conflicts" opens `Overlay::SyncConflicts`
(`tui/sync_conflicts/`: a pure `model.rs` whose keys name an M5.3
`select::Choice`, and `draw.rs`); `App::choose_sync_conflict` submits the
choice's `Restore` or `Dismiss` request, then a `Sync`, and the overlay holds
the request id; `App::poll_sync_conflict_choice`, on each status tick, reads
its outcome without waiting (`v2::client::outcome`) and drops the conflict or
shows the runner's refusal. "Protect file from
sync" and "Stop protecting file" are `EntryCommand`s that reach
`App::protect_entry` (`tui/sync_engine/protect.rs`), which calls the
`SyncEngine`'s `protect` / `unprotect` (M5.8); `App::edit_protection` gives
the editor-tab opener its `EditProtection` on a bound workspace. The brain panel is
optional and derived from `AdmissionRegistry`. Normal Main exit retires Main
into `MainHistoryState::Reserved` without auto-relaunching;
`open_or_focus_brain` (`Ctrl+M`) focuses Main when admitted or reopens/launches
it through the shared ensure-Main path. The
brain-directory view keeps its own `scope`/`rescope`/`search_refresh` for
bucket rescoping (`Ctrl+R` / palette search rows). Unlike the pre-merge shell
there is no `Exit` enum — the shell just returns from the event loop on quit
(the tasks view never handed a plan back), and `Ctrl+T`/`Ctrl+B` switch views
in-process rather than exiting.

### `pty_pane.rs`
`PtyPane` is a dormant-capable `AgentTransport` that spawns a complete
`LaunchSpec` under a pseudoterminal (`portable-pty`),
streams its bytes through a `vt100` parser, and exposes the screen for
rendering. Reader / writer / non-reaping leader-observer threads; `send` /
`resize` / `scroll_*` / `is_alive`. `src/pty_pane/shutdown.rs` owns the
non-reaping leader-exit observer (`kqueue` `EVFILT_PROC` on macOS/BSD,
`waitid(WEXITED | WNOWAIT)` on Linux), attached immediately after
`spawn_command`, that keeps the leader unreaped as a zombie pinning PID and
PGID in the kernel until `shutdown()` drains the `setsid` process group (with
bounded 3-stage escalation `SIGHUP` 400 ms -> `SIGTERM` 600 ms -> `SIGKILL`
1000 ms, explicit `group_drained` tracking across early-leader-exit and timeout
retries, post-drain leader reaping, and safe `Drop` signaling without
`kill(pgid, ...)` fallback on `ESRCH` plus bounded 50 ms reaping with
asynchronous observer-thread handoff for slow exits). It applies the
spec's selected workspace cwd before
the child starts and has no frontend-specific command or input knowledge. It
clears the inherited process environment, then applies only the launch spec's
selected workspace/actor values, hook metadata, narrow frontend necessities,
and a fixed `TERM`. The command string runs through fixed `/bin/sh -c`, which
preserves configured command parsing without sourcing login or interactive
profiles that could recreate filtered environment values.
`src/pty_pane/replacement.rs` filters the byte stream on its way to the
emulator, across reads, so that U+FFFD and a sequence cut short keep their
column: the emulator gets a placeholder, and the drawn frame and the text
snapshot show U+FFFD. When the stream ends, the reader hands the emulator the
placeholder for a sequence the end cut short. The filter does not track escape sequences, so a U+FFFD or
a cut sequence inside one (in a window title, say) is substituted too. Every
other byte passes unchanged, and the capability query replies read the
unfiltered bytes.
`src/pty_pane/narrow.rs` resizes the emulator, first blanking each wide
character that a narrowing would cut.
Real-PTY transport and shutdown/pinning regressions live in the owned
`pty_pane/tests.rs` and `pty_pane/shutdown_tests.rs` children so
the production modules remain focused on transport and teardown behavior.

Observer attachment errors are handled by `pty_pane/observer.rs`. An error
before any reap retains the child and its unreaped PID/PGID, while closing unused
PTY handles because no reader was started. Shutdown retries the non-reaping
observer before signaling and stays retryable if attachment still fails. The
macOS fast-exit path is different: it attempts reaping only after group-empty
proof, and a subsequent reap error never retains a signal target. This keeps
controller ownership release dependent on actual group-exit proof even when
PTY startup only partially succeeds.

### `session.rs`
Compatibility launch planning: re-exported `agent::AgentKind`,
`Plan::{Resume,Fresh}` (chosen from actor-scoped DB resume candidates), and
`build_llm_command`, which adds the legacy shell `cd` prefix around the command
translated by the selected adapter and returns a typed error for a blank legacy
session ID. `env_for` and `env_for_skill_session` remain only
as compatibility helpers for pure callers and tests. Live TUI panels build
complete `LaunchRequest` values: the adapter supplies common workspace identity
and `BRAIN_AGENT_KIND`; the main panel's `HookMetadata` adds instance, PID,
state DB, and response attribution, while a skill-session panel adds only
`BRAIN_SESSION_DONE_URL` and `BRAIN_SESSION_TOKEN`. `claude_cmd`, `codex_cmd`, `pi_cmd`, and `default_agent_frontend`
(which frontend this machine opens with no selector flag; resolved in
`agent::default_frontend` right after bootstrap, since env needs a workspace)
are machine-local brain env values. Each configured command is parsed through
`agent::direct_command` (per-frontend option grammars, allowlisted prefix
assignments, native/verified-package/single-`exec`-forwarder resolution) and
screened by `agent::preflight` (static configuration-layer inspection, bounded
direct-exec probes under `agent::command_probe`, and single-flight
identity-keyed capability caching) before Brain invokes any frontend probe or
launch, and Brain never depends on a shell alias.

### `workspace/selector.rs`
The selector every suggested command echoes back, plus strict-selector
enforcement. Bootstrap records the resolved canonical name once; message builders
read it through `suggest("sync setup")` so a remediation reads
`brain sync setup -w family` rather than sending someone to the default
workspace. The same module owns `BRAIN_REQUIRE_WORKSPACE`: Brain sets it on the
children it spawns, and `bootstrap` refuses such a child that names no workspace,
so a code path that forgets `-w` fails instead of silently targeting the default.
Both decisions are pure (`with_selector`, `violates_strict_selector`).

### `manual_session/` and `state/manual_session/`

`manual_session/` is the pure domain boundary: stable `ManualSessionId`, trimmed
ASCII case-insensitive unique `ManualSessionName`, Main/Additional roles, and
ordered `ManualSessionRecord` values. `state/manual_session/schema.rs` owns
schema v14 and its v13 down operation. `store.rs` owns atomic register, attach,
replace, rename, close, rollback, and lock release; `store/sql.rs` owns exact scoped SQL
and ordered position compaction. `tui/state/services/manual_sessions.rs` exposes
those semantic persistence effects to App without exposing the database.

The mapping is scoped by frontend, workspace UUID, actor, and interactive
channel. It is separate from native `brain_sessions` history, so a new native
conversation can replace one mapping without changing its title or order.
Startup reads mappings in `runtime/builder.rs`, passes them through `AppInit`,
and restores Main before Additional rows. An unmapped Main may adopt one
eligible recent conversation; mapped sessions only attempt their exact native
ID. Skill tabs remain untracked, and Receiver sessions use their own durable
conversation and cleanup contracts.

### `skill_session/`
The skill-session model and its cross-process completion bridge — one dedicated
ephemeral session per prompt, in its own brain-panel tab (see
[features.md](features.md) and [integrations.md](integrations.md)).

- `mod.rs` — the pure model: `SkillSessionKey` (`DailyTriage` or `Custom(index)`),
  `SkillSessionSpec` (`title` / `prompt` / `command_label`), `available` (builtin
  daily triage, gated on the workspace's daily-triage check, plus the parsed
  `skill_sessions` env array), and `runnable` (what may be *started* now: offered
  minus running, the decision that hides a row while its session runs).
- `prompt.rs` — the launch prompt: the workspace's prompt plus the appended
  completion protocol, and the `BRAIN_SESSION_DONE_URL` / `BRAIN_SESSION_TOKEN`
  names. Pure, so a user's own skill needs no brain-specific edits.
- `signal/` (`mod.rs`, `slot.rs`, `slot_tests.rs`) — the cross-process on-disk
  completion bridge. `mod.rs` holds pure `parse_signal` (rejecting unsafe token
  filenames) and `ready_to_close` (holding tab close until every path the run
  declared in `require` exists; core declares none, so an empty list closes at
  once), plus `read_signal` / `clear` / `clear_all`. `slot.rs` enforces TUI-only
  authority: the TUI creates an exclusive `0600` `<token>.slot` file under
  `<workspace-cache>/skill-sessions/` via `register_slot` (`O_NOFOLLOW`) before
  spawning; `POST /local/<lease>/w/<ingress>/session/done` calls
  `record_done_authorized` (`slot::publish_authorized`), which never creates
  directories or slots, opens only an existing slot with `O_NOFOLLOW |
  O_NONBLOCK`, acquires an exclusive `fs2` lock, revalidates regular-file
  `0600` mode, same inode, workspace ID, token, non-retired flag, and optional
  capability, and publishes the first valid `<token>.json` via atomic
  no-replace `hard_link` + temp unlink (`PublishOutcome::{Recorded, Ignored,
  AlreadyRecorded}`). On completion, close, failure, or contention, `clear` ->
  `retire_slot` marks `retired = true` under the same exclusive lock before
  unlinking `<token>.json` and `<token>.slot`, so a concurrent or late POST
  cannot recreate a retired signal or cross workspaces. Deliberately ignorant
  of *what* `require` paths are — see the extension-agnostic rule in
  [AGENTS.md](../AGENTS.md).
- `editor.rs` — the `brain env set skill_sessions` walkthrough (pure list
  arithmetic + a thin prompt shell).

### `state/`
The SQLite state layer (`rusqlite`, WAL) at `<workspace-cache>/state.db`.
`brain_sessions` tracks Claude, Codex, and pi sessions by a composite agent-kind,
session-ID, workspace-UUID, actor-ID, and channel key with a `locked_pid` lock
and `active`/`completed` completion status;
`meta` stores the `panel_side` layout preference and the
`skills_install_receipt` (binary version, compatibility revision and managed
manifest digest), with `skills_synced_version` retained for older readers. The resume
model is scoped lock + recency behind `agent::session::SessionStore`
(`reap_dead_locks`, `sessions_by_recency`, `claim`, `register`, `release`,
`mark_active`, `mark_completed`, `completion_status`). The `PanelSide` enum lives here since
it's the persisted value. `receiver/` separately owns durable logical
conversations, immutable inbound jobs, explicit lifecycle and retry state,
expiring owner fences, transcript/native-session bindings, and schema v13
recovery, notice, and response-delivery metadata. Schema v7 added the retry origin required to distinguish
pre-acceptance launch retries from progressed recovery work; schema v8 added
exact receiver-session registrations; schema v9 added opaque job tokens,
post-spawn lifecycle timestamps, and the bounded observation cursor; schema v10
added independent lifecycle deadlines, attempt identity, the lifetime/current
observation split, the pending unavailable-notice intent, and the exact
superseded instance/session cleanup fence; schema v11 added the independent
finite unavailable-notice writer lease; schema v12 added immutable response
envelopes, exact delivery attempts, finite delivery claims, provider result
classification, and retry or ambiguity state. Schema v13 moved cleanup gating
into unavailable-notice outbox rows and removed
the obsolete job columns. Schema v14 additionally owns the `manual_sessions`
mapping described above; it does not change receiver v13 contracts.
`frontend_contract.rs` owns the one `agent_kind` column contract every stored
frontend name obeys. The allowed list is built from the frontend registry, so
learning a frontend needs no schema edit, and any table whose stored `CHECK` has
drifted is rebuilt when the database is opened. The 0.91.0 pi migration's down
path uses the same rebuild to restore the pre-pi list, dropping the rows only pi
could own.
The state contracts, nonblocking provider executor,
and App tick consumer are active for every semantic response kind.
See
[data-model.md](data-model.md) and [integrations.md](integrations.md).

### `ownership/`

Machine-wide live conversation ownership: one owner per native conversation on
the computer, independent of the shared server's message-routing authority.

```text
TUI, agent hooks, status/release ──► per-boot ownership record
                                      (conversation ownership)
TUI ── register, heartbeat ───────► shared server (message routing)
                                      │
                                      └── checks ownership registration
```

The server can disappear without freeing a conversation. A claim does not
make a TUI reachable. The release command can mutate only after proof.
Every ownership decision is a **pure function** in `decision.rs`; OS process
probes, kernel locks, SQLite storage, and the guard stay thin shells around
those decisions, and anything uncertain protects the conversation.

The implemented units of `src/ownership/` are:

| Unit | Job |
| --- | --- |
| `model.rs` | Plain types (`TuiId`, `NativeConversation`, `BindingReceipt`, `SessionRole`, `LaunchState`, `AgentProcess`, `TuiRow`, `LaunchRow`, `Owner`) with no runtime dependencies. |
| `decision.rs` | Pure functions: `tui_life`, `agent_life`, `claim_decision`, `release_decision`, and `claimable`. |
| `process.rs` | `ProcessProbe` trait, `SystemProbe` (start time, process group membership, and `boot_id`), and the only code in this module that runs `/bin/ps`. Nothing here sends a signal: `kill(..., None)` and `killpg(..., None)` only query existence, because a process ID can change hands between checking and signaling. |
| `guard/` | The per-launch agent guard (`brain __agent-guard`), split into `mod.rs` (`COMMAND`, `AgentGuard`, `AgentGuard::arguments`), `files.rs` (`Guards::{new,lock,stop,create,is_held,missing_request,request_stop,remove}`), and `run.rs` (`run_if_asked`). It uses two owner-only files under `~/.cache/brain/ownership/<boot-id>.guards/` (mode `0700`, never recreating a missing ownership directory and rejecting symlinks or hardlinks): `<nonce>.lock` (`0600`, exclusively flocked by the guard for its full life) and `<nonce>.stop` (`0600`, written by another Brain process to request shutdown). At launch the guard verifies it leads its process group (`getpgrp() == getpid()`), locks `<nonce>.lock`, verifies the TUI's live lock is held (writing refusal text best-effort so a closed PTY master or stderr pipe still exits `125` without starting the agent), spawns the agent, blocks group termination/terminal signals on itself, and spawns a watcher thread on the TUI's live lock. While the TUI lives the guard does nothing (ignoring any `.stop` file) and passes on the agent's exit code. Once the TUI's live lock drops, the watcher latches TUI death, drops its handle to the dead lock file, sends `SIGHUP` to its own process group (`kill(0, ...)`), waits for `<nonce>.stop`, and then runs the normal quit stages (`SIGHUP` 400 ms -> `SIGTERM` 600 ms -> `SIGKILL` 1 s) against its own group; after the direct agent exits, a dead TUI is latched once so the guard stops polling the dead live-lock file (preventing lock-file reaping or re-locking from making a dead TUI look live or contending with live-lock scans) and keeps holding `<nonce>.lock` until its process group is empty (`is_alone`). `command::server::killall` excludes `brain __agent-guard` processes because their trailing arguments carry the agent's command text. |
| `witness.rs` | The out-of-cache per-boot witness note (`~/.config/brain/ownership/<boot-id>.json`) and its writer lock, distinguishing first use and interrupted creation from a lost record, with bounded retry (`READ_RETRY_LIMIT`) across atomic rename replacements. Depends only on `schema::error` and `schema::fs`. |
| `schema/` | Per-boot SQLite record location (`~/.cache/brain/ownership/<boot-id>.db`), split into `error.rs` (`RecordError` and rusqlite/IO classification), `fs.rs` (paths and private-directory/path-error helpers shared with `witness.rs`), `record.rs` (DDL, `Record::{open,open_read_only,reopen_for_recovery}`, `RecordFile::require_current` for the file and its note, `RecordFile::require_identity` for the ID inside), `cleanup.rs` (`remove_earlier_boots`, `is_present`, `remove_all`), and thin re-exports in `mod.rs`. |
| `store/` | Short SQLite transactions (`tuis`, `launches`, `claims`, `read`) with no probes or waits inside a transaction, guarded before and after by `RecordFile::require_current`. `begin` in `mod.rs` is the only way into one. It first requires the ID inside the database through `RecordFile::require_identity`, then an intact record. Shared read and write boundaries validate claim structure, row content, orphan references, and the exact claim behind every recorded launch conversation once per transaction. Every successful `add_claim`, including an already-held ID, advances the launch revision; `settle_rotation` atomically checks the owning TUI and the receipt/snapshot/current revision before deleting the previous claim. |
| `recovery.rs` | `SettlementStore` (short checked record operations implemented by `Record` and `Ownership`), `Judge` (evaluates `tui_life` and `agent_life` with live locks, guard locks, and `ProcessProbe` off the UI thread and outside SQLite transactions), `Reach` (`ClearStopped`, `StopIdentified`), `Settled`, and `sweep` (delegates to `sweep_snapshot`, which checks `RecordFile::require_current` before each launch and idle-TUI cleanup, settles matching launches, removes guard files only after a revision-matched `Record::clear`, and drops idle dead TUIs). After all TUI and agent probes, `Judge::settle` rechecks the original record and complete owner snapshot through `SettlementStore::current` immediately before asking the guard to stop. A changed owner returns `Changed`; a lost record returns `Lost` with no stop request. `Judge::stop` writes `<nonce>.stop` and waits up to 4 s for fresh `AgentLife::Stopped` proof; it never sends a signal. |
| `handle.rs` | `Home` (record home, boot ID, `ProcessProbe`, live-lock check, optional guard binary), `Ownership` (`register`, `claim`, `home`, `tui_id`, `record_file`, `with_record` checking `require_current` before and after every transaction), `LaunchIdentity`, and `ClaimRefusal` (`Open`, `Protected`, `Record`). |
| `immediate.rs` | Non-waiting interactive record access: try the shared mutex, temporarily use a zero SQLite busy timeout, and restore the prior timeout even on unwind. The same before/after identity and transaction-content checks apply. |
| `abandoned.rs` | Shared retry custody for exact never-spawned preparations. Drop only enqueues. Drains copy the pending snapshots without holding the queue mutex across record I/O, and remove each only after checked cleanup finishes. Maintenance, subsequent claims, and ordered final leave drain the queue. `clear_prepared` compares the complete captured launch inside an immediate transaction; changed, foreign, started, and replacement-file rows cannot be cleared. It never owns a lease or creates an ownership reference cycle. |
| `updates.rs`, `store/updates.rs` | Coalesced title and reserved-Main release intents for an exact originating launch. Maintenance and ordered leave apply checked full-row/revision comparisons, with cancellation checked after acquiring the writer; stale targets never become later instance occupants. |
| `lease.rs` | `LaunchLease` for one claimed launch: `mark_spawning` (creates `<nonce>.lock` and advances to `Spawning` before a process can exist, returning `Option<AgentGuard>`), `spawn_failed`, `mark_running` (records PID immediately and captures start time asynchronously on a worker thread), `mark_stopping`, `confirm_exit` (moves `Main` to `Reserved` and releases other roles, removing guard files), and `release`. Dropping a lease before `mark_spawning` queues its exact claim for deferred cleanup. An explicit pre-spawn refusal may do the same with its captured `Spawning` row. Dropping a possibly spawned lease keeps its claim until confirmed exit or post-TUI recovery. |
| `service.rs` | TUI upkeep on `Ownership`: `recover` (workspace- or machine-scoped sweep on its own verified connection, rejecting a lost or swapped record before reopening), `maintain` (takes this TUI's owned launch snapshots before invoking a receipt reader outside the record lock; settles only versioned `BindingReceipt` evidence matching both snapshot and current revision, then clears proven-stopped machine-wide claims), `protects` (checks `Held::{Session,Instance}` for other TUIs, failing closed on any unreadable record), `judge_refusal` (verifies hook refusal files against the record, settles dead-TUI leftovers, and re-checks current ownership on `Settled::Changed`), `rename`, `release_reserved_main`, and `leave` (releases reserved Main, drops an idle TUI row, and returns any launches whose agents did not stop). |
| `release.rs` | Manual and bulk release on `Home`: `Target` (`Session` or unique/exact `launch:<nonce>` prefix of at least 8 characters), `address`, `Reason`, `StuckSession`, `Released` (with exit codes and user messages), `Home::stuck` (read-only list of dead-TUI launches not proven stopped; selection targets retain the full native ID or launch nonce independently of the abbreviated display address), `Home::release` (opens read-only first so live, protected, absent, or declined targets never create or touch the record; refuses live or unproven TUIs before checking their agents; passes `Reach::ClearStopped` when confirmation was not requested and `Reach::StopIdentified` only after confirmation; re-verifies record identity before mutating and cleans up an idle dead TUI after clearing), and `Home::clear_all` (sweeps with `Reach::StopIdentified` only when a record exists, then reports remaining stuck sessions). Protected-process diagnostics bracket member listing with fresh group evidence; changed evidence suppresses the list, and stable lists explicitly identify their ownership as unverified with no termination advice. |
| `report/` | Read-only status from `store::read`, process evidence, registry fallback and the server client. `mod.rs` builds the report and `render.rs` formats the terminal view. |

**Claim path (`Ownership::claim`):** runs off the UI thread with no transaction
open while probing or waiting. It filters placeholders via `claimable`, then
loops up to `MAX_DECISIONS` (8) times: read `owner_of` inside `with_record`,
evaluate `tui_life` (and `agent_life` only when `TuiLife::Gone`) via `Judge`,
run `claim_decision`, and commit `Record::claim` in `BEGIN IMMEDIATE` (retrying
if `ClaimOutcome::Changed` because the row moved on).

| `ClaimDecision` | Action in `Ownership::claim` |
| --- | --- |
| `Grant` | Commit `Record::claim(..., Expected::Free)` and return a `LaunchLease`. |
| `Transfer` | Atomically replace this TUI's own `Reserved` Main row at its exact revision (`Expected::Replace`), remove any stale guard files for the replaced launch, and return a `LaunchLease`. |
| `ClearThenGrant` | Atomically delete the dead TUI's proven-stopped launch at its exact revision (`Expected::Replace`), insert the new launch and claim in the same transaction, remove the old launch's guard files, and return a `LaunchLease`. |
| `StopThenDecideAgain` | Re-verify `RecordFile::require_current`, call `Judge::settle(..., Reach::StopIdentified)` to ask the guard to stop and wait for `AgentLife::Stopped` plus revision-checked `Record::clear`, then either refuse as `ClaimRefusal::Protected` (if `Protected` or `StillRunning`) or loop to re-read `owner_of` and decide again (`Cleared`, `Changed`, or `InUse`). |
| `RefuseOpen` | Refuse immediately with `ClaimRefusal::Open { workspace, title }` without waiting for the other TUI. |
| `RefuseProtected(why)` | Refuse immediately with `ClaimRefusal::Protected { owner, why }`. |

Every `RecordFile` retains the home and boot ID that named its record. Its
`require_current` check requires both the original database file and the safe
witness note naming the same record ID and inode. Existing `Record` and
`Ownership` handles, launch leases, final spawn and guard-stop checks, and
heartbeat re-registration all use that boundary. The check reuses the bounded
nonblocking witness reader without a database query, process probe, or writer
lock. Notes exceeding 8192 bytes are lost authority, matching the hooks. The
reader limits actual reads to 8193 bytes, so growth after the metadata check
cannot cause an unbounded read. Losing only the note therefore has the same
effect as losing the record; restoring its exact original contents and private
permissions permits reuse.

A database can also stop naming itself while its file and note stay the same.
Opening a record, and every transaction on a connection opened earlier, therefore
requires `meta` to hold exactly one row with the ID from the note. A missing,
different or second row, even one repeating the same ID, is `RecordError::Lost`.
The transaction checks this after it holds its lock and before it reads or writes
an owner, so a claim that waited for another writer sees what that writer left.
Writing the original ID back permits reuse on the same connections.

`require_current` stays limited to files, because the TUI calls it on its own
thread and must not wait for SQLite there. A TUI notices an ID lost inside the
file at its next maintenance or ownership operation. Stopping an agent that a
controller already owns does not need the record.

`startup_migration::live` exposes `LiveGuard::lock_name` and `lock_held` so
ownership can inspect whether a TUI's kernel-flocked live lock is still held
without modifying or removing it.

**TUI integration**

`AppInit` and `AppContext` carry the shared optional `Ownership`; immutable
config refresh preserves it, and production startup always supplies it.
`controller_for_transport`
and the separate recovery controller both receive it. Manual requests name Main
(`Brain`) or the Additional title, skill requests name the configured title, and
both receiver paths name `Email` or `SMS`. Recovery retains its persisted frontend,
even if the current TUI selects another one. Additional renames update the workspace
mapping and visible tab immediately. The machine title changes only for a spawned
controller; accepted preparations reload the saved name and publish it after spawn.
This preserves the pending lease's exact snapshot if preparation is canceled.
Neutral unit fixtures deliberately use `None`. The 0.125.0 migration installs
the matching hooks. Both standalone hooks repeat these integrity checks and also
decode every stored row, as `Record::contents` does, inside each transaction that
claims, binds, or undoes a claim. Periodic ownership maintenance is a separate step.

After the identity check, every operational snapshot, targeted ownership read, and
mutation validates the claims table's columns, composite primary key, launch index, row values, and
claim-to-launch-to-TUI references within its transaction. It also requires every
non-null launch `native_id` to have a claim with that exact frontend, native ID, and
launch nonce. Extra claims and a null `native_id` are ordinary. This includes the
final current-owner read before a guard-stop request and the later clearing
transaction, so damage after an earlier snapshot cannot authorize either action. The
shared validator scans claim content once per transaction; targeted reads do not
decode every TUI or launch. Registration additionally decodes all TUI and launch
rows before inserting its TUI in the same immediate transaction. The final spawn
barrier validates integrity and compares the published row, original preparation,
and exact conversation claim in one read snapshot. Process and guard probes
remain outside transactions.

What each piece of process evidence proves:

| Evidence | What it proves |
| --- | --- |
| No process has the ID, and its group is empty | The agent and everything in its group ended. |
| The ID now has another start time | The same. The kernel does not reuse an ID while its group exists. |
| The ID has the same start time | Nothing. macOS reports whole seconds and Linux hundredths, and an ID can come back sooner. |
| A probe that failed | Nothing. |
| A check that was right a moment ago | Nothing about the moment of a signal. The ID can change hands in between. |
| A kernel lock that only the agent's guard takes is held | The guard lives, so the group it leads is the agent's group. |

### `test_leases.rs`

The `test-leases` Cargo feature: `lease_ms(shipped, test)` picks the receiver
recovery waits at compile time (used by `state/receiver/recovery_policy.rs` and
`state/receiver/store/reconciliation.rs`), and `log_build` leaves the marker the
live matrices look for. Off by default and never installed. See
[testing.md](testing.md), "The test-lease build".

### `server/`
Brain has one machine-wide, TUI-lifetime shared process. It serves the local
habits and triage routes, owns the public route grammar, and authenticates and
durably admits receiver requests only for enabled workspaces with live TUI
leases.

The lifecycle is closed around those TUIs except for the explicit browser-only
habits lease. Startup registers lease authority after singleton acquisition;
heartbeats renew only the registered lease; recovery re-enters the election
after a stale generation.
The final orderly unregister stops the process immediately, while the watchdog
stops it when the final crashed lease reaches TTL. A background habits lease
keeps the process alive without a TUI until `brain habits kill`; a TUI
registration replaces that lease. If a peer TUI keeps the
process alive but the selected target is unavailable, the handler sends one
unavailable response and creates no job. Accepted work is stored in the exact
workspace DB, but the shared process has no offline routing mode, queue
consumer, or agent launcher.
- `server/router.rs` — pure exact-component mapping for the two machine-wide
  provider paths `/sms` and `/email`, which name no workspace, and for
  capability-protected local
  `/local/<lease>/w/<ingress>/{habits,habits/done,session/done}` paths. Global,
  malformed, missing, and extra-component routes are rejected, including the
  retired ingress-scoped provider paths.
- `server/receiver/routing.rs` — pure selection of one workspace from the
  destination a provider payload names (Twilio's `To`, a Resend payload's
  `to`/`cc`) matched against each registered workspace's own
  `twilio_from_number` / `resend_from_email`. Returns the workspace, `Ambiguous`
  when two publish one address, or `Unknown`; never a guess.
- `server/workspace_route.rs` — resolves the typed ingress through the live
  lease table first; a provider route reaches it through the ingress this
  process remembers for the addressed workspace. Shared-process routing captures a generation-bound lease
  ticket under the control-state mutex, reloads and verifies the registry,
  root, and portable manifest without that mutex, then revalidates the exact
  live authority revision before returning a `WorkspaceContext`. Heartbeats
  preserve that revision; registration and enablement changes create a new
  authority incarnation. Removal or expiry leaves no accepting authority, and
  any later registration advances the remembered revision even when every
  lease field is reused. Revision advancement is checked before the lease
  transition, so an unrepresentable next revision leaves all authority state
  unchanged. `workspace_route/loader.rs` owns the injectable verified-context
  loader, leaving the parent focused on route authority and error semantics.
- `server/request.rs`: the HTTP facade after pure routing. It resolves local
  capabilities or provider destinations, applies body limits, dispatches the
  selected route, and translates receiver failures to provider-facing
  responses. `request/email_response.rs` renders coded email JSON outcomes and
  logs the same code and message. `receiver/email_policy.rs` owns the pure,
  machine-configured recipient domain validation and filtering before address
  selection. `server/mod.rs` remains the thin lifecycle and URL entry point.
- `server/http/` — the shared process's bounded, connection-closing HTTP/1.x
  request parser and response writer. Request heads are capped at 16 KiB, IO
  starts with one absolute two-second monotonic parse deadline, and each
  accepted connection carries one request. Local actions retain that deadline
  through response flush. Receiver requests keep it through the bounded body
  and local provider verification, then enter one fixed 30-second
  provider/handoff/response phase, but cannot enter it after the parse
  deadline has elapsed. The parser rejects conflicting or repeated
  framing, unsupported transfer codings, invalid field names, and malformed
  or over-limit chunk/trailer grammar. Field values strip only HTTP
  `SP`/`HTAB` optional whitespace; forbidden controls and Unicode whitespace
  are rejected.
  Chunk extensions are outside the deliberately extension-free safe subset.
- `server/http_workers.rs` — a fixed four-worker, process-lifetime HTTP set
  over a loopback `std::net::TcpListener`. A start gate prevents any worker
  from accepting until all four spawns succeed; partial startup therefore
  rolls back before a body can be consumed. Workers route before reading any
  local action body, and local habits and triage bodies are capped at 16 KiB.
  The lifecycle/control loop never owns body IO or waits to join a held worker
  during final-TUI shutdown.
- `server/receiver/` owns the ordered inbound pipeline. `http/` loads only the
  selected workspace's provider configuration after ingress resolution;
  `http/sms.rs` and `http/email/` return typed provider outcomes while they
  verify and normalize provider input; Resend retrieval is capped at 1 MiB per
  response and ten seconds per request; `http/email/body.rs` is the pure
  prompt-shaping half: HTML-only mail becomes readable text, `http/email/fetch.rs`
  falls back to the fetched subject when no readable body remains, and the result is
  bounded at 16 KiB with an explicit truncation notice before it enters an
  isolated receiver launch prompt;
  `dispatch.rs` resolves the selected workspace's portable actor, while
  `dispatch/deliveries.rs` owns in-flight provider-ID exclusion and the bounded
  verified-unavailable Email discard set. Durable provider deduplication and
  queued capacity live in `state::receiver`; `dispatch/final_authority.rs` owns
  the repeated persisted-intent and exact-TTL admission checks, and
  `dispatch/pipeline.rs` owns the durable acceptance call. Verified unavailable
  Resend IDs enter discard memory before any state DB is opened, so later
  availability cannot replay them into a TUI. An exact in-flight ID records a
  deferred discard and receives 503 until the pending acceptance resolves;
  `admission.rs` linearizes cancellable exact-lease admission with revocation,
  while `dispatch/tests/late_revocation.rs` exercises the production pipeline's
  synchronized final admission boundary and `dispatch/tests/deliveries.rs`
  covers provider-ID state; the receiver-specific DB open installs the short
  absolute handoff remainder before configuration and migration, then dispatch
  refreshes and rebinds that remainder before acceptance lock waiting;
  `job.rs` defines
  the immutable serialized `InboundJob`; `control.rs` is the pure reading of a
  message as a `/new` or `/restart` command plus the queue cut a restart makes;
  `unavailable.rs` owns the one-response,
  no-retry discard result; and `attachments.rs` stages media for the TUI.
- `server/control/` owns the bounded newline-delimited JSON protocol. `codec.rs`
  caps frames, requires one frame followed by EOF, and applies one absolute
  deadline before every read, write, and flush attempt, including successful
  progress. `connect.rs` creates a safe nonblocking Unix socket and polls it
  only until that same deadline, without spawning an unjoinable connector.
  `client.rs` carries the deadline through connect, write, and read, and
  performs a bounded connect/elect/register handshake for startup and recovery.
  `client/lease.rs` owns lease mutations. `status.rs` owns non-electing
  process, exact-workspace and registered-TUI inspection. Control protocol 4
  adds a typed `tui_id`, `StopIngress` and `LiveTuis`. `brain server status`
  (`command/server/status.rs`, `ownership/report/`) joins two sources: the
  ownership record says who owns a conversation, and the server says who is
  registered. `LiveTuis` lists only TUI
  identity, workspace identity/name, PID, receiver intent and accepting state;
  an oversized list is omitted as a whole at the 16 KiB frame boundary. Receiver
  status reads the process record once, then obtains live lease count and exact
  receiver state from one generation-bound response. Both status requests use
  immutable lease projections. Every shared control request, status included,
  first removes expired leases through `receiver_authority.rs`. Table
  transitions and HTTP routing only filter by expiry. The
  focused `server/` children keep the state machine separated by responsibility:
  `listener.rs` owns socket IO, `registration.rs` owns live-TUI filesystem
  validation, `shared_request.rs` owns two-phase deadline-bounded requests,
  `rejection.rs` words the log line of a refused request, and
  `receiver_authority.rs` owns route/admission transitions plus the only
  expiry-removal path, which control requests and the watchdog share. Their tests are split into request/deadline, route-authority,
  receiver-admission, and shared-fixture modules. The watchdog supplies periodic pruning and guarantees final crashed-lease
  shutdown without traffic. The generation-bound workspace-ingress lookup
  returns only the ingress from that workspace's exact live accepted registration.
  `server.rs` copies validation capabilities under the state mutex, reopens registry plus
  manifest identity, compares the TUI-resolved root without retaining it,
  verifies the live singleton and reads this boot's ownership record without
  that mutex. The named TUI must match the workspace and PID and hold its live
  lock. The server never creates or changes the ownership record and never
  decides conversation ownership. It then
  rechecks generation and deadline before creating a lease. An
  exact replay of an already-accepted registration is idempotent, while any
  competing lease or changed identity remains rejected. `heartbeat.rs` renews or generation-safely
  re-elects and re-registers after a crash through an injected scheduling seam.
  Its production clock requires the original ownership record before entering
  recovery. Record loss preserves an existing lease but prevents another
  election or registration. `StopIngress` retains the lease, revokes pending
  receiver admissions and advances routing authority once; heartbeat and replay
  cannot make a draining lease accept messages again. Local routes compare
  `LeaseTable::registration_revision` instead, so agents can still finish.
- `server/security.rs` owns pure Twilio HMAC, Resend/Svix HMAC, and the ordered
  authenticate-then-resolve decision for enabled portable identities.
- `server/lifecycle/` owns the shared-process boundary. `paths.rs` places
  `process.json`, `control.sock`, `election.lock`, and `server.log` below one
  machine-wide directory. `state.rs` owns the minimal generation-tagged record;
  `election.rs` owns the pure start decision, directory advisory mutex, exact
  owner checks, and parent-to-child token handoff with retained parent cleanup
  until child publication. Its explicit, bounded completion retries transient
  mutex contention only while the exact parent token remains. Fallible token
  inspection reports filesystem and JSON failures without consuming the
  cleanup capability, so callers may repair and retry;
  `process.rs` owns detached election orchestration, coordinated whole-line
  lifecycle log appends, retained elected-child
  observation through `Child::try_wait`, immediate lifetime-waiter ownership
  for each published elected child before parent handoff cleanup, the hidden
  server loop, and signal
  cleanup; `watchdog.rs`
  applies clock-injected expiry plus the bounded initial-registration deadline;
  `lease.rs`, `table.rs`, and `decision.rs` own typed leases and latched
  final-shutdown decisions; `table/status.rs` owns immutable status
  projections, while `table/transition.rs` owns pure revision/identity helpers
  and table tests are split by registration versus expiry behavior. Signal
  flags and cleanup ownership precede process
  state publication. The table and process record never contain roots, users,
  credentials, prompts, logs, or message bodies.
  `lifecycle::pid_alive` remains the stable seam for sync callers.
- Receiver intent mutations live at the registry boundary. One pure
  `receiver_transition` decision feeds CLI start/stop, startup
  `--with-receiver`, and palette toggles. `RegistryStore` reloads under its
  interprocess transaction and verifies the selected canonical name still owns
  the expected UUID before saving. After persistence, a generation-bound
  control refresh names only the workspace UUID; the shared process reloads
  the authoritative record and updates a matching live lease if present. This
  path never elects a process. The elected lease is the sole live-TUI route
  authority. Receiver command
  dispatch and setup remain in `command/server/receiver/mod.rs`; the exact
  mutation, refresh-warning, and status decisions live in its focused
  `enablement.rs` child, with their tests under `enablement/tests.rs`.
- `server/routes/habits/` — the habits MVC route and embedded frontend. GET
  and completion POST handlers receive an already-resolved workspace context;
  the rendered page preserves that context's opaque ingress and exact live
  lease capability in its POST URL. A lease that supersedes a browser-only
  background lease for the same workspace inherits that one capability for its
  own lifetime, so a page rendered before a TUI started keeps routing.
  Unknown, no-live-TUI, unavailable-root, and identity-mismatched routes
  are rejected and never fall back to the machine default.
- `server/routes/session/` - the capability-protected local skill-session
  completion controller: publishes an authorized completion signal into a
  TUI-registered slot via `record_done_authorized` (see `skill_session/signal/`).

The shared HTTP process resolves receiver ingress availability before loading
credentials, users, prompt data, or the workspace state DB. A request is
accepted only after provider authentication, actor resolution, final authority
revalidation, and an atomic insert or deduplication in the exact workspace's
durable receiver queue. Complete serialized jobs remain bounded at 1 MiB. The
acceptance transaction resolves provider and exact-job duplicates before it
counts `queued` rows, then rejects a sixty-fifth queued job without inserting a
conversation. Progressed, retrying, failed, and done rows do not consume that
queued capacity. Failed-storage, full, disabled, and missing targets receive
one channel-specific unavailable response and create no new row. Successful
provider IDs are authoritative in SQLite, not process memory; memory only excludes
simultaneous requests and retains up to 1024 verified-unavailable Email
discards. A verified unavailable duplicate of an in-flight ID receives 503
until the pending admission resolves and promotes its deferred discard.
Immediately before durable admission, dispatch reserves the final five seconds
for the HTTP response and derives one handoff deadline capped at two seconds
and at the start of that response reserve. It revalidates the retained
generation, authority revision, receiver enablement, and live lease under the
control mutex. The commit path reloads persisted intent outside the mutex, then
acquires control once, samples the monotonic clock, revalidates the exact
route and admission identity, and atomically commits the cancellable admission
before unlocking and entering durable enqueue. Disable, unregister, and disable-enable
ABA either cancel before commit or wait only until the control request's
absolute deadline outside the mutex. A deadline rejection performs no later
disable or unregister mutation. Watchdog expiry removes the exact lease and
cancels every matching pre-commit admission before shutdown. Exact route and
TTL authority are checked again immediately before admission commit, without
waiting for the watchdog interval. The same final admission boundary first reloads the selected
canonical registry record and requires the exact workspace UUID's persistent
receiver intent to remain enabled, so a lost live-refresh notification cannot
let a raced disable enqueue. Only after that filesystem IO does the combined
commit operation acquire control, sample the monotonic clock inside the lock,
revalidate exact live authority, and perform the admission CAS before unlock.
It then installs the exact remaining duration before SQLite WAL configuration
or schema reconciliation. After the database opens, dispatch recomputes and
rebinds the remainder before acceptance lock waiting. The deadline is checked
again after commit before provider success. Provider and database IO never run
while the control mutex is held.

Queued inbound work never interrupts the interactive main panel or another
receiver run. The one recurring receiver tick claims new work only while
persisted intent is enabled and its local run is idle. Disabling intent does not
abandon a pending or active claim: the same tick continues renewal and
freshness for a pending claim and completion, child-exit, and cleanup management
for an active run. A pending claim cannot start a new ordinary or recovery
process until re-enable;
pending attachment IO is cancelled without blocking, while the exact claim is
retained and renewed until staging can restart after re-enable. The tick
renews an already claimed job before honoring the sync-freshness gate, then
claims the oldest ready durable row by `(received_at_unix_ms, job_id)`, plans
through `AgentController`, and launches a new background receiver tab. One
background staging generation holds that FIFO position, so later arrivals
remain durable and unclaimed until the active run reaches a terminal
outcome. Background receiver insertion, completion, and removal always preserve
keyboard focus, the active main view, modals/filters/scroll, and any existing
tab selection; when admitted into an empty panel, `reconcile_brain_after_change`
opens the split on the saved side and selects the receiver as the sole visible
tab (keeping keyboard focus on the main view), and removing a sole receiver
collapses the panel back to full width. A second receiver-run insertion is rejected and its supplied
controller is shut down without changing tab state or focus.
Ordinary receiver probe and registration rejection use interactive shutdown
before controller preparation. These controllers have no machine lease to settle,
so stopping their transport does not drain unrelated abandoned preparations.
The existing exact workspace-registration cleanup, owner checks and retries
remain in order. The shared cleanup helper retains any registration when the
stop fails or remains pending.
The idle claim transaction holds SQLite's immediate writer reservation while
it checks for a queued exact `/restart`. A ready restart refuses the ordinary
claim so the next control scan can apply its cut. Ingress that commits after
the claim instead sees an already active owner, which the restart deliberately
preserves. An already claimed `/new` may finish after intent is disabled, but
its fresh boundary returns to idle and cannot claim following work until intent
is enabled again.
`tui/app_sync.rs` holds inbound dispatch behind a pull when downstream state is
more than two hours old and exposes current sync state to the footer and
palette. The common receiver prompt classifies task-capture requests as task
creation instead of immediate execution, unless the sender explicitly asks for
both, requires any link in a reply to be the full destination URL rather than a
shortened one, and ends with the trusted job token's exact marker. Claude and Codex
submit and post-tool hooks feed the same content-free Python observation
writer. The pi extension feeds it acceptance from pi's `input` event and
progress from its tool events, with no history scan on either path. Native
Claude/Codex `agent_id` child hooks are rejected. The owner-only,
advisory-locked JSON snapshot is at most
4096 bytes; same-directory flush and atomic replacement make its monotonic
revision safe across duplicate or concurrent delivery. It retains the first
accepted, progressing, and completed timestamps plus the latest monotonic
progress timestamp, but never stores prompt, tool, response,
sender, recipient, attachment, cwd, credential, or transcript content.
Before deriving a later phase, the writer descriptor-walks the absolute cache
path without following links, makes the opened workspace-cache and observation
directories owner-only, and performs lock, temporary-file, replacement, and
directory-sync operations relative to the confined directory descriptor. A
symlinked ancestor or lock leaf fails closed. It opens any prior snapshot in
nonblocking mode where supported and validates the same
regular owner-only descriptor, byte bound, exact schema, lifecycle, and
token/instance/session lineage before and after one bounded read. A replaced,
malformed, or ambiguous entry is preserved and cannot be normalized into
trusted evidence by a later hook.
Each new boundary time is clamped to the latest retained producer evidence, and
a later pulse must strictly advance that producer time, so a wall-clock rollback
cannot publish an invalid timeline. The constructed
snapshot is validated again before replacement.
Revisions stop at SQLite's maximum signed integer. Once saturated, later
producer events preserve the last valid snapshot instead of writing evidence
the durable store cannot represent. The bridge represents a trusted exact Stop
over saturated accepted or progressing evidence as terminal settlement without
a snapshot mutation, distinct from rejection. This lets the stop transaction
publish its completed-session row and separate artifact while the durable store
retains the maximum cursor.
Completion may create revision 1 with null intermediate timestamps when submit
and tool evidence was missed; private text remains separate. A
verified artifact completion retains the strict lifecycle completion timestamp
when the same poll observed it, even when that producer evidence is later than
the renewed lease. After claim renewal and exact artifact/lifecycle validation,
the App samples a separate fresh clock for terminal authorization. The producer
timestamp never participates in the lease comparison; when no completed
lifecycle boundary exists, that fresh App time is also the durable fallback.
After the committed answer-ready boundary, Brain durably acknowledges exact
controller shutdown before any other App may continue cleanup. Exact session
release and private artifact removal then progress independently, and task
reload plus the immediate push wait for both. A fixed-capacity cleanup-only
registry detaches the completed background tab while retaining its exact
`AgentController`. One oldest entry is retried per cleanup pass and failures rotate to
the back, so later FIFO agent work keeps using the single receiver tab while
multiple confirmed-exit attempts progress fairly. When all eight cleanup slots
are occupied, the next completed run remains in its exact tab instead of
dropping controller authority or private artifacts. A synchronous PTY
spawn failure releases the exact registration and claim, shuts down the new
controller once, and records a durable pre-spawn retry with a clock observation
sampled after cleanup, without changing the main panel. Successful spawn is the
no-auto-replay boundary: Brain immediately reauthorizes and commits `launched`
before tab allocation. Owner loss or a store error before that commit preserves
the exact registration and leaves `launching` fenced; allocation or later owner
loss preserves `launched`. None of those successful-spawn outcomes becomes a
retry. Exit, shutdown, and lease expiry clean local resources but do not release
durable correlation or make any fenced state claimable again; BR-16 owns that
ambiguous recovery policy. Every
channel's final body is shaped by `server/reply/`, whose `plain_text/`
submodules (`block.rs` for line-level scaffolding, `inline.rs` for spans) are a
pure markdown-to-plain-text pass applied to SMS before the length decision;
email renders safe HTML from the original Markdown and a readable stripped
plain-text alternative. Final answers, notices, and control acknowledgements
all enter the semantic durable outbox. The bounded provider executor in
`server/delivery.rs` keeps network latency off the TUI event loop. Receiver bodies are capped at 1 MiB by the
shared parser, and the shared fixed worker set prevents one slow provider call
from blocking every route. The final orderly lease stops the process
immediately; final crashed-lease cleanup follows the lifecycle TTL.
The schema-v12 outbox, frozen renderer, provider-specific retry policy, atomic
App answer/control/notice transactions, and separately claimed semantic-response
worker live behind `state::receiver`. Terminal result, reconciliation, and
pre-provider-IO expiry use one pure frozen-authority fallback decision and one
exact transaction. Each delivery tick records content-free phase and stable
terminal-reason diagnostics; read-only status renders those counts without
creating or migrating state.
Fresh-App cleanup discovery orders eligible durable cleanup rows by their last
attempt, then creation time and job ID. Every incomplete row is durably moved
behind its peers before the next pass, so a persistent row-specific session,
artifact, task-reload, or sync failure cannot starve a later exact cleanup. If
the provider worker cannot be constructed, the executor retains the exact
claim long enough to publish one typed, definitely-not-accepted transport
result. The ordinary policy consumes one bounded attempt and schedules its
retry instead of repeatedly releasing and reclaiming the same due row.
Orderly shell teardown runs the receiver-specific stage before generic agent
controller shutdown. It cancels, reaps, and joins attachment work and may record
an exact Planning retry only for work that has not spawned. For a successful
spawn without an answer it removes the exact local receiver tab and local
instance files without releasing or retrying the durable correlation. A
lifecycle completion boundary alone remains nonterminal; there is no
observation-only answerless completion branch.
For answer-ready work it retries every parked cleanup controller once and keeps
the exact controller, session, and artifacts intact unless shutdown is
confirmed and its handoff is durably acknowledged. The next enabled tick
reconciles expired `launching`, `launched`, `accepted`, and `processing` rows
before restart controls or new claim work.

### `lib.rs`
Re-exports the modules so integration tests in `tests/` and the thin binary
entry point share one compiled module graph. `main.rs` calls this library
surface instead of privately declaring every module a second time.

## Build / run loop

`run.sh` rebuilds `target/release/brain` whenever any `Cargo.toml` or any
`.rs` file under `src/` or `crates/` is newer than the binary, then refreshes
the binary's mtime so a change cargo does not relink for (a workspace crate
`brain` does not depend on) cannot rebuild on every launch, then `exec`s it (build chatter goes
to stderr so stdout stays clean). The user never types `cargo run`. Manual
rebuild:

```sh
( cd path/to/brain && cargo build --release )
```

## Invariants the code depends on

- **`Bucket` declaration order is the display order** (Projects → Areas →
  Resources → Archive). The picker's `sort_by` and `build_display_rows`
  rely on the derived `Ord`.
- **The binary's stdout is only intentional short-lived CLI output:**
  `config/env/version`, `workspace list`, the `receiver` details listing and the
  `receiver email` / `receiver phone` addresses, explicit plain-task output,
  help, and non-TUI logs mirrored by `--verbose`. Clap errors and diagnostics go to
  stderr. The TUI renders to `/dev/tty`.
- **Every keyboard shortcut has a command-palette row.** Each row in
  `tasks::shortcuts::ALL` (`src/tasks/shortcuts/table.rs`) names the `Command`s
  its key runs, and a guard test
  fails the build if `catalog_rows` does not list one of them. A second guard
  pins the exempt list — cursor movement, paging, scrolling, `Esc` on an error
  banner, and `Ctrl+P` itself — so widening it is a deliberate edit. Every
  direct shortcut enters `App::execute_command` or
  `App::execute_global_action` rather than reimplementing its action inline.
  `Ctrl+X` and the Close picker both dispatch typed `CloseTarget` values
  through `App::close_session_target`.
- **The command palette is the parent set of every command.** `catalog_rows`
  returns the same commands in every context; only the wording changes
  (for example, **Focus Main** vs **Reopen Main**, and **Close all manual
  sessions (keep saved)** vs **Restore manual sessions**), and a command whose
  target is missing raises a target picker instead of being hidden. The sole
  permitted omission is a workspace capability (the assignment controls of a
  single-member workspace).
- **The brain panel is optional and derived from `AdmissionRegistry`.**
  Visibility, tab projection, and `SelectionState` derive strictly from
  admitted `SessionHandle`s. Startup restores Main then saved Additional manual
  sessions unless `--no-manual-sessions` suppresses startup restore for that
  run. Closing or exiting Main places it into `MainHistoryState::Reserved`
  (holding its native lock until TUI quit without auto-relaunching). Any
  admitted session (Main, Additional, Skill, or Receiver) can be explicitly
  closed; closing an unanswered Receiver atomically settles it via
  `Db::cancel_receiver_run` in one `IMMEDIATE` transaction with a cross-kind
  terminal delivery guard so a committed final answer always outranks
  cancellation. Failed manual/skill launches record metadata + safe cause in
  `FailedSessionRegistry` for **Retry failed session**.
- **Exactly one frontend session per brain instance is locked at a time.**
  A session-start bridge may update an exact registered tuple or rotate an
  already registered active lineage; it rejects unregistered events and frees
  the instance's other sessions on every accepted start
  (so `/new` leaves the prior conversation resumable). Its authorization and
  mutation share one `BEGIN IMMEDIATE` transaction, so concurrent rotations
  recheck target ownership after serialization. `release` clears the lock on
  exit; guarded dead-PID lock reaping also runs after recovery, successful
  clearance or maintenance, saved manual preparation, and applicable refusal
  judgments before retry is exposed.
- **A committed completion always has a durable response artifact.** The Stop
  hook stages a unique synced file, acquires `BEGIN IMMEDIATE`, rechecks and
  updates the same exact locked session scope, publishes and syncs the artifact,
  then commits. A failed publication or commit rolls back and cleans up only
  that attempt; a concurrent SessionStart rotation is rechecked after writer
  serialization.

## Dependencies

Beyond the picker's core (clap, ratatui, crossterm, nucleo, walkdir,
anyhow), the persistent shell pulls in four crates, all mirroring the `tasks`
sibling so the two projects share a stack:

- `portable-pty` + `vt100` + `tui-term` — spawn, parse, and render the
  selected agent frontend's embedded PTY.
- `rusqlite` (`bundled`) — the WAL state DB shared with the SessionStart
  hook; `bundled` avoids a system libsqlite dependency.
- `uuid` (`v4`, `v5`): fresh runtime/workspace/task identities plus
  deterministic task identities for fixture-tested legacy migration.
- `include_dir` — embeds the repo's `skills/` dir (SKILL.md + scripts) into the
  binary so a public cloner needs no repo checkout; `brain skills sync` writes
  them out. Multi-file skill assets rule out `include_str!`. It embeds the tree
  exactly as it sits on the *building* machine, so `embed::is_build_artifact`
  drops build litter (`__pycache__/`, `*.pyc`/`*.pyo`, `.DS_Store`) on the way
  in: a `.pyc` records the absolute path it was compiled from, which would ship
  the builder's filesystem layout inside a public binary.
- `signal-hook`: installs safe SIGINT/SIGTERM flags for the shared process.
  The accept loop observes the flag and lets its generation owner remove only
  the matching process record and control socket, without unsafe signal code.
- `fs2`: provides Rust-1.88-compatible advisory locking for the shared-server
  election mutex and lifecycle log, avoiding unsafe platform calls while
  serializing exact owner reaping, parent-to-child adoption, and complete log
  line appends.
- `toml_edit` (`parse`, `display`): parses Codex TOML configuration layers and
  `-c` / `--config` overrides losslessly and serializes merged inline tables
  for scoped project and hook trust without hand-parsing quoted keys, unicode
  escapes, or mixed standard/inline profile tables.
- `nix` (`dir`, `event`, `fs`, `poll`, `signal`, `socket`, `user`): provides
  safe descriptor iteration, non-reaping `kqueue` process-exit observation
  (`event`), effective-UID checks (`user`), filesystem operations, nonblocking
  Unix-socket setup, readiness polling, and socket-error inspection. Cleanup recovery duplicates and
  iterates its held parent descriptor, so a swapped parent path cannot redirect
  discovery. Each scan visits at most 256 directory entries, including
  unrelated entries, and fails closed at that fence. A recovery rescan starts
  from the first entry. Quarantine recovery validates directory type and
  ownership without
  following links, opens no-follow when permissions allow, and changes mode
  through the verified descriptor. If a restrictive umask made a newly created
  quarantine unopenable, recovery first uses portable flags-zero `fchmodat`
  relative to the held parent, then opens no-follow and revalidates device,
  inode, type, and owner. It does not depend on path-based no-follow chmod.
  The random quarantine name also carries a `pending` or `active` phase.
  Brain atomically promotes the held directory through its parent descriptor
  after moving the artifact and before any artifact unlink. After unlink,
  direct cleanup and recovery make one final no-follow observation through the
  held parent descriptor that the original leaf is absent before removing the
  quarantine and reporting success. Legacy socket cutover additionally uses
  a no-follow descriptor traversal from the cache root and retains the validated
  socket-parent descriptor across recovery, liveness inspection, and removal,
  so replacement of the parent pathname cannot redirect any operation. It uses
  atomic no-overwrite `linkat` restoration so a raced socket returns to the
  exact pathname without replacing a later leaf. Once restoration is needed,
  Brain retains the owner-only quarantine hard link as durable recovery
  authority instead of trying to prove safety with a later pathname check. It
  relinks from that authority whenever the exact name becomes absent and never
  unlinks the authority during automatic migration. Its
  sibling singleton proof uses a no-follow, nonblocking descriptor read capped
  at 32 bytes, and never reopens the legacy socket for a connection probe.
  Stable `std` does not expose that Unix directory stream or a cancellable
  Unix-domain `connect`; enabling the existing crate's `dir` feature avoids
  unsafe code and adds no dependency.
- `serde_json`'s `raw_value` feature: the sync engine's table adapters change
  one top-level key of a `.METADATA.json` and keep every other value byte for
  byte (`src/sync/v2/table/ordered_json.rs`). A feature of a crate Brain
  already uses, not a new crate.
- `brain-sync` (path dependency, `crates/brain-sync`): the offline-first sync
  engine in this repository's Cargo workspace. Brain depends on it to give the
  engine its table adapters (`src/sync/v2/table/`). It adds no crate from
  outside the workspace: its own dependencies are already Brain's, except
  `rustix`, below.
- `sha1` (0.10; in `crates/brain-sync` since M6.2): genesis matches a file
  with its legacy copy by the SHA-1 that B2 and rclone list, taken in the
  same streaming read as the file's SHA-256. Brain already depended on
  `sha1` 0.10, so it adds no crate to the build.
- `rustix` (1.x, `fs`, `process`; `crates/brain-sync` only): the sync engine
  installs a file by atomic exchange, which `std` cannot express.
  `rustix::fs::renameat_with` gives safe `EXCHANGE` and `NOREPLACE` renames
  (`renameatx_np` on macOS, `renameat2` on Linux) between directories opened
  without following links. The same crate's safe `flock` serves the M4
  runner election, and `process` is enabled for that runner. `nix` 0.28
  wraps `renameat2` and its flags on Linux only. rustix 1.x was already in
  the lock file through other crates, so it adds no new crate to the build.
  See
  [sync-engine.md](sync-engine.md), "Installing a file".
- `notify` (8.x) — cross-platform filesystem observation for the **C4
  auto-sync watcher** (`src/sync/watch.rs`). Linux uses the recommended native
  backend. macOS uses notify's one-second `PollWatcher`, because FSEvents can
  silently omit valid changes; this was reproduced by the real-filesystem
  watcher integration test. All decision logic remains in the pure,
  clock-injected `watch::Debouncer`, so we depend on neither
  `notify-debouncer-full` nor `notify-debouncer-mini`. The v2 watcher
  (`src/sync/v2/watch.rs`) uses the same crate with its default features and
  the native backend on every platform, because the v2 runner's periodic
  reconcile covers what FSEvents drops. It adds no crate.
- `tui-tree-widget` (`0.24`) — the brain-directory **tree sub-view**'s
  widget. It is **state-only**: `TreeState` exposes `key_up`/`key_down`/
  `key_left`/`key_right`, `open`/`close`/`toggle`, and `selected`, with no event
  handling and no filesystem access of its own. That is exactly what lets brain
  keep the walk, the keymap, and every decision in its own pure functions
  (`src/tree/`) and hand the widget nothing but built items and a selection.
  `0.24` is the line built on ratatui 0.30's crates, so it moves together with
  `ratatui`, `tui-term` and, through `tui-term`, `vt100`.
  The rejected alternatives were `ratatui-explorer` (a single-directory `cd`
  in/out list rather than a tree, which owns its own filesystem reads, input
  handling, and theme — duplicating `entry`, `open_target`, and `keymap` — and
  showing a directory its own way) and hand-rolling (~150 lines the widget
  already provides and tests). See [decisions.md](decisions.md).
  One gotcha the tests have to know: `TreeState`'s navigation reads the
  identifier list the widget recorded on its **last render**, so it is inert
  until the tree has been drawn once. Harmless in the running app (a frame is
  drawn between keystrokes); in tests, select directly rather than navigate.
- `pulldown-cmark` (`default-features = false`, `html`) — CommonMark parsing for
  the email channel's HTML part (`src/server/reply/html.rs`). The agent answers
  in markdown and a mail client renders HTML, so the two have to be bridged;
  a correct CommonMark implementation is not something to hand-roll for an
  email body. Default features are off to drop the crate's bundled CLI and
  `getopts`. The *outbound SMS* direction stays on brain's own line-oriented
  `reply/plain_text/` pass, which is intentionally not a parser — see
  `docs/decisions.md`.

Architecture tests depend directly on **`syn`** with its `full` and `visit`
features. The active TUI dependency guard uses a complete Rust syntax tree to
pin event-loop routing without adding a parser to the shipped binary. The
former receiver-queue guard's direct `proc-macro2` dependency is gone with that
obsolete in-memory consumer boundary.

`brain sync` also depends on **`rclone`**, but as an external command, not a
Cargo crate. A protocol 2 workspace starts one `rclone rcd` daemon per runner
(`crates/brain-sync/src/remote/daemon/`) and drives it over a private unix
socket. The legacy engine runs `rclone bisync` (`src/sync/run/`). Either way
the user's own `rclone` install does the transfer, with its remote configured
only through environment variables. It's a soft prerequisite, checked only
when a sync needs it (see [integrations.md](integrations.md)), unlike the hard
`markdown-to-pdf` gate.

### `share/` and `tui/share/`

`cli/share.rs` declares `brain share [path] [--expires duration] [--json]`;
`command/share.rs` supplies the terminal path prompt and themed progress.
Dispatch requires one ready selected workspace and runs before task/TUI gates.
The ordinary stdout contract additionally includes a download URL or share JSON.

`share/duration.rs` owns unit parsing and the seven-day maximum; `path.rs`
resolves cwd-relative paths and canonical workspace containment. `archive.rs`
streams filtered directory contents into a ZIP64-capable deflated archive and
atomically renames the completed file. Its `.brain-share-*.tmp` file is excluded
by existing sync/watch rules. `workflow.rs` holds the UUID sync lock across
remote identity verification, private-bucket/credential validation, archive
creation, exact-file upload, and URL signing. It refuses active workspace
rollouts. The injected `Backend` boundary tests ordering and failure behavior
without touching cloud accounts. Every upload consumes `VerifiedRemote`.

`transport.rs` authorizes the configured application key with curl over stdin,
checks bucket privacy, discovers the S3 endpoint, and uses rclone's B2 transport
for checksum-aware `copyto`, then its S3 transport for an exact-object `link`.
S3 uses B2's filename encoding to address the uploaded object consistently.
Credentials remain in stdin or process environment. Returned URLs and provider
responses are never diagnostic log data. Signing validates the explicit expiry
instead of accepting a provider's silently clamped duration.

`tui/share/` owns the path/expiration/progress/result modal, renderer, and child
worker. The worker runs the CLI with the canonical workspace selector, expected
UUID, explicit path/duration, and JSON output. Captured progress is polled by
App's recurring tick; no cloud IO or compression runs on the event loop.
The overlay owns the child process group and terminates/reaps it on cancellation
or shutdown. The result remains visible after automatic clipboard copy.

The new `zip` 6.x dependency (MSRV 1.83, compatible with Brain's 1.88 contract)
enables only the deflate-flate2-zlib-rs feature. It provides portable streaming
ZIP64 writing, UTF-8 filenames, and explicit member filtering without an
external zip/Python prerequisite or a hand-written archive format.

### Native removal UI and maintenance composition

`tui/task_mutation/{worker,native,coordinator,projection,snapshot}` owns one process-local
FIFO for native completion, deletion, read-only previews, and recovery. The
worker receives owned requests and pinned `CommandContext` values, never App,
terminal, service aggregates or agent controllers. It reaps finished handles
without blocking the event loop. `AppServices` owns the coordinator: every
accepted job retains its own monotonic identity and recovery metadata, while a
modal generation fences only display updates. All requests preserve submission
order, so a later deletion preview sees earlier native mutations.

`TasksState` keeps authoritative task/habit rows separately from projected rows.
UUID-scoped completion and removal effects are applied whenever rows change;
views, target pickers and logical state consume that projection. Settlement
removes only its own failed effect. Known committed effects survive refresh
errors until accepted evidence is known to follow their commit. Selection follows immutable identity,
with the nearest surviving row as fallback. Completion captures identity and date
when its confirmation opens, resolves UUID under task-store ownership, and treats
an already-done occurrence as an idempotent result. Legacy rows use the existing
workspace-scoped deterministic UUID.

`tui/task_removal/{state,input,render,effects,actions}` owns consent display and
choices. A ready Apply closes immediately and hides its targets. Read-only
preview text explicitly says nothing has been deleted; Cancel remains selected
and `d` confirms only an available Delete action. Full fingerprints, native
revalidation and durable receipts remain authoritative. Stale consent restores
visibility and requires another explicit preview and confirmation. Recovery
records outlive newer jobs and remain available through Remove. Errors and
warnings use the persistent error banner without replacing a newer modal.

Queued task ownership retries only typed SQLite busy/locked acquisition errors;
ordinary CLI ownership retains its bounded timeout. No mutation or external
operation is replayed as a lock retry. Worker results include refreshed rows and
separate committed outcomes from downstream warnings. A disconnect triggers an
evidence-only worker reconciliation; unreadable outcomes remain explicitly
unknown until a later authoritative refresh. A persistent saving line appears
across main views. Every normal exit route passes the same accepted-job guard;
read-only previews alone do not prevent exit.

`tasks/removal/maintenance/{preview,validate,history}` freezes pure backlog
candidates into typed intent. The planner composes dependency substitution,
project cleanup, deletion history, and notes from original snapshot inputs.
Scoped notes are read under task ownership. The ordinary executor enriches its
fresh snapshot from saved intent and retains complete plan equality before apply
or resume. Backlog commands perform no independent canonical or agenda writes.

### Installer-owned skill compatibility transition

Version 0.102.25 registers `startup_migration/task_deletion_skills.rs` as the
mandatory managed-skill callback. An invocation-owned `RefreshAttempt` shares
one complete coordinator result with explicit all-workspace repair, including
failures. Bootstrap and TUI no longer rerun that coordinator. Down takes removal
operation ownership before task ownership, settles authenticated local journals
without adapters, recovers managed installation, and invalidates only DB success
receipts. The ownership manifest and immutable removal receipts remain intact.

Ordinary startup completes mandatory managed-skill compatibility before machine
version stamping and command dispatch, including patch upgrades that do not
cross the managed migration boundary. The traversal callback and final check
share one invocation-owned attempt, so successful or failed work is retained
without a second refresh. An earlier migration failure returns before this
final check; setup preparation, when pending, completes before compatibility.

`install.sh --target-source CHECKOUT` builds a selected local Brain package while
the current installer owns the transition. It freezes one executable in a private
same-filesystem stage, carries its SHA-256 through preflight/apply, and renames
that exact candidate into place. A downgrade retains the installed newer helper;
other transitions retain the built helper. Preflight precedes replacement and
down migration. Both directions migrate and apply the staged target package before
replacement. Historical cross-boundary
`__migrate` calls without installer refresh protocol 1 fail before mutation.

The hidden `__refresh-workspace-skills` route exits before ordinary bootstrap.
Its arguments are `--target-binary`, `--target-version`, `--phase prepare|preflight|apply`
and `--expected-target-sha256`, and optional `--from-version` generation evidence.
Current installer apply also supplies `--replace-binary` and, when an executable
exists, `--expected-installed-sha256`. `skill_refresh/replacement.rs` owns final
digest revalidation, atomic rename and directory sync after migration and package
publication. Protected finalization starts at coordinator 0.106.14; modern-split
0.106.0-0.106.13 helpers must first be upgraded before a downgrade.
The modern installer supplies the digest in both
phases; apply requires it. `skill_refresh/{target,sources,replica}.rs` validate
byte identity, snapshot complete no-follow inputs and render actual target bytes
with exactly `-w NAME skills sync` in a disposable one-workspace registry.
Private HOME/XDG/TMP, empty integration env, original UUID/name and minimal config
contain the target's startup writes. The helper validates a target-only core
inventory and full customized output, then uses the existing managed-install
transaction and fallible workspace DB stamp. No target receives new flags.
`skill_refresh/package.rs` plans typed complete current or explicit legacy packages
at the live read-only boundary. It projects source and config patches into separate
private inputs. Current output uses the shared checked compiler and includes
instructions plus the retained extension snapshot. Historical output is validated
against the shared down projection and actual target core inventory. Only the
customization-free core inventory is cached between roots. Live AGENTS/config/source
snapshots and typed provenance are revalidated before the shared transaction.
Exact target-template recognition supports re-upgrade without stale backup replay.
The sync lock precedes operation/task and install ownership. Preflight and apply
still refuse pending receives. Coordinator 0.106.20 adds `skill_refresh/recovery.rs`
as an explicit preparation phase before read-only preflight. It validates available
registered identities, acquires each affected UUID's sync lock, and continues one
interrupted pull through `startup_migration/receive.rs` and the actual sync pipeline.
Completed receives use the shared package reconciler without transport. The bounded
installer pull disables automatic resync/check-access repair and retains completed
conflict evidence. Preparation runs no machine migrations, target projections, task
schema seeding, or version stamping. No pending receive means no network work.
Optional `--recovery-binary` carries the stable installed path (or built executable
for a fresh install) solely for shell-quoted diagnostics. Downgrade checks all
registered roots before preparation or publication.

`startup_migration/invocation.rs` holds a shared machine invocation lock through
ordinary dispatch and the full TUI lifetime. Hidden maintenance takes exclusive
ownership, with no inherited-environment bypass. Contention refuses immediately.
After shared ownership, ordinary startup verifies its compiled version against
the executable now on disk, rejecting a stale process loaded before replacement.
Help/version exit before locking. Exclusive ownership continues through final
replacement; `invocation/quiescence.rs` conservatively checks bounded no-follow
historical TUI/server evidence. It never stops a process or removes that evidence.
Uninstrumented historical ordinary commands cannot join this new guard; their
existing workspace sync/install locks remain the available coordination.


Supported profiles are audited 0.101.0 (schema 1/revision 0), audited 0.105.3
(schema 1/revision 1), and the running coordinator's exact current version
(schema 2/revision 2). Unknown target versions fail before replacement. These
trusted-build profiles are not executable authentication or an OS sandbox; the
digest detects changed bytes, not adversarial same-user hash/exec races.

Automatic skill reconciliation owns its bounded contention policy in
`skills/reconcile/lock.rs`: thirty seconds per root, monotonic deadline, at most
25ms polling, and typed `InstallBusy` retries only. Direct install acquisition
remains fail-fast and reuses root/portable validation before and after obtaining
ownership. Recovery, inspection, receipt reads, rendering, and publication follow
ownership; timeout cannot authorize a stale receipt.


### Safe removal consent and managed-repair diagnostics

`tasks/removal/presentation` projects captured plan edits into named task edges,
project memberships and successor handoffs. CLI JSON/human output and the native
modal consume that same projection without rereading files or exposing snapshot
bytes. The planner captures only the labels needed by affected relationships,
including names in an unchanged other-kind store, and enriches rejected dependency
edges before discarding edits. Saved plans default missing display labels for
compatibility; execution equality excludes only that label map.
Dependency expansion memoizes completed removed-node results across the batch;
visiting state still rejects cycles and missing nodes only in traversed paths.

`skills/diagnostic` carries closed repair categories and validated relative
artifacts through ownership checks, reconciliation, mandatory startup and target
refresh. A retained failed report preserves workspace name/UUID without rerunning
its attempt. Target plugin collisions are checked against the actual target core
inventory before customized rendering; child output remains private.

Worker snapshots capture the current authoritative-refresh revision at enqueue.
An intervening refresh fences the delayed snapshot; settlement still accounts for
its job, while one coalesced FIFO snapshot request obtains fresh rows off the
UI thread. Worker snapshots remain ordered relative to each other and do not
invalidate later FIFO results. Existing deletion operation IDs survive failed
status, resume and abandon requests; only a new Apply failure known to precede
operation creation clears its preallocated ID.

Accepted FIFO snapshots also record the last job they follow. A settled effect
retires once that coverage reaches its job, even if the canonical UUID has since
been reopened or restored. Independent refreshes retire already settled effects;
pending effects remain projected. Rejected or failed snapshots provide no coverage.
Disconnect reconciliation preserves operation/receipt fingerprint contradictions
as unknown outcomes with recovery identity; receipt-only fallback requires a
proven missing operation record.


## SMS queue and start receipts

`server/request.rs` reports queue admission or running/required workspace sync in the SMS
receipt. `state/receiver/store/start_notice.rs` selects pending SMS receipts
only after persisted frontend acceptance. The App services start-notice worker
uses the bounded provider executor independently of agent ownership. The
receiver tick settles this progress attempt before starting terminal answer
delivery, while continuing agent work. Shutdown cancels both provider workers.

A verified final completion also proves receipt when the submit hook was missed;
its pending start notice is attempted before the final answer.

The receipt checks the same two-hour freshness rule as dispatch using a
non-creating, zero-wait journal reader that includes committed WAL data.


The focused `agenda` bundle owns planning and artifact references. `todo` retains
native task/habit ownership and compatibility handoffs, and triage orchestrates
its focused collaborators only when needed. The shared checked compiler supplies
the workspace prelude and self-contained legacy task context to both ordinary
installs and selected agenda-only capability views; there is no new loader.


### Prepared package generations and interrupted receives

`skills/generation.rs` reconciles and captures published AGENTS bytes with their
checked extension snapshot under the sync/install boundary. It releases both
locks before frontend compatibility probes. `LaunchRequest` retains that one
generation for every adapter, including manual, skill-tab and receiver-recovery
launches. Actor/channel/access authority remains separate. Selected machine skill
files retain their existing live-source semantics, while their workspace extension
contribution comes from the captured generation.

`sync/journal/receive.rs` persists a UUID-bound `receiving` record before any
incoming portable writes. Successful transport and semantic task reconciliation
advance it to `reconcile`; the shared package coordinator clears it only after
complete publication and success stamping. `sync::command` already owns the sync
lock and calls `skills::reconcile::after_receive` without reacquiring it.

A `receiving` record blocks ordinary dispatch, launch and push. The narrow
`startup_migration/receive.rs` continuation accepts an explicit registered-root
`sync --pull` or `sync repair` (including the hidden `init` alias): normal
prerequisite migrations run first, then one verified pull or existing resync repair
completes before package callbacks and the machine stamp. A failed transfer keeps the
record retryable. A completed mismatch retains `reconcile` evidence, reports a
conflict, and never starts another transport automatically.

Selected capability artifacts are content-addressed by the complete checked rendered
inventory under `skill-generations/actors/<actor>/<digest>` in the UUID cache.
Publication reuses the installation lock and non-following snapshot materializer;
an existing matching generation is verified without deleting or rewriting it.
These retained trees are separate from transient MCP cleanup. Preparation freezes
the selected catalog before instruction composition and native probes.

Empty-root classification uses the shared exact whole-managed-frame shape predicate
after mandatory package ownership verification. It does not recompile unapplied
optional sources or treat the predicate as ownership proof. Current generated
instructions cannot retain user prefix/suffix prose; reconciliation replaces it
before this classification.

Current compatibility checks inspect the complete owned package under installation
ownership without creating sync state. They check the receipt, pending receive and
active sync ownership before and after inspection. A persistent unlocked sync file
is not active ownership. The inspection lock is released before any fallback publication
reacquires sync then installation ownership and revalidates. Automatic writers use
the existing bounded 30-second contention policy; explicit contention stays immediate.
Before explicit publication, existing snapshot ancestry and file-shape checks reject
a redirected sync directory or final lock path before lock acquisition.

`brain_sync::durable` holds every durable flush of a file or of the drive, so tests can
ask for a plain `fsync` (`BRAIN_TEST_PLAIN_FSYNC`, see
[testing.md](testing.md#plain-fsync-under-cargo)); production always flushes
with `F_FULLFSYNC` on macOS.

`sqlite_snapshot.rs` supplies internal read-only receive and receipt evidence. It
captures the database and WAL without following symlinks, requires stable repeated
content fingerprints and file identity/timestamps, and lets SQLite read only
private copies. Each pass streams through an 8 KiB buffer, bounded by the initial
file length plus one byte; a file that grows or changes during a pass starts the
next pass. Database size has no arbitrary ceiling. Capture retries at most three
times, then fails with the typed `SnapshotChanged`, which skill refresh treats as
contention with another writer, like a busy lock. The temporary directory is 0700,
files are 0600, and cleanup follows success or failure. No live source sidecars are
created and committed WAL evidence is retained. Machine skill ownership preparation
parses only typed skill declarations; full MCP validation remains in launch planning.

Completed-receive diagnostics preserve a sanitized cause from the actual source,
instruction, publication or receipt stage. Per-file extension capture attaches its
existing relative origin; the receive wrapper never substitutes an AGENTS diagnosis.


`env/repair.rs` admits only named `env set agent_capabilities[.skills]` requests
at the existing one-shot startup preparation seam. The ordinary invocation guard
still encloses the entire operation. Normal selected-workspace bootstrap validates
identity, the existing env setter validates candidate skill declarations and bundled
ownership before saving, and mandatory all-workspace reconciliation follows.
A committed correction followed by a failed reconciliation is reported distinctly.
Other env commands keep ordinary startup ordering; no general migration bypass or
second dispatch is introduced.

Compatibility lock acquisition validates cache ancestry and the ephemeral sync
lock's non-following file kind, then delegates ownership to the existing sync
lock primitive. It does not fingerprint live lock contents: an owner may unlink
its path while an observer is between metadata and content reads. Regular files
and absence are accepted; symlinks, directories and special files remain refused.


Skill-session launch preparation preserves typed sync contention through
`AgentController`. `BrainPanelState` retains pending skill specifications, deduplicated
by session key. The skill-session tick observes sync ownership before retrying through
the same controller launch path; it never blocks the event loop waiting for the sync
lock.

### Session errors and log export

`agent::frontend` preserves interrupted-receive classification through
`AgentError`, while `tui/app_manual_session/launch` separates readable status
feedback from complete per-run diagnostics. `tui/logs_view` clamps scrolling to
the wrapped content's last page, including on initial opening and resizing.
`logging/export` owns bounded recent-file reads and diagnostic excerpt context;
`command/logs` (`mod`, `path`, `list`, `interactive`) and
`tui/app_actions/logs` share that exporter and the text-file adapter in
`open_target` plus the clipboard in `clipboard`. Log palette commands are global and
require no task or directory target. `brain logs FILE [--copy]` has no workspace
bootstrap requirement and still follows ordinary machine migration ordering.

The palette adds two palette-only global actions with no direct shortcuts:
`GlobalAction::CopyCurrentLogPath` ("Copy current log path") opens
`Overlay::LogPath(LogPathModalState)`, which reads `logging::session_files()`,
copies the current segment path immediately through `clipboard::copy_path`,
and lists every session file (current first, `[current]` badge, role,
workspace, and time range) when rotation or related server/runner/hook files
exist. Its width is a pure function (`log_path_modal_width`) that fits the
full path on one line whenever the terminal allows it and wraps only on
genuinely narrow terminals. `GlobalAction::SearchBrainLogs` ("Search brain
logs") opens `Overlay::LogSearch(LogSearchState)`, which discovers retained
files through `logging::index::discover_logs` and live-filters by date, time
range, role, workspace, filename, and PID (including `today` and
`yesterday`); `Enter` views the file in the Logs view, `Ctrl+O` opens it in
the editor, and `Ctrl+Y` copies its path. Cycling into `MainView::Logs` with
`Ctrl+L` or `Ctrl+H` auto-loads the current run log when no `LogsView` exists
yet, so the view never renders blank, and `LogsView` shows the displayed
file path in its title bar with bounded tail reads for the receiver log.
CLI parity is exact: `brain logs path` resolves PID-verified live pointers
before falling back to the newest matching finished file, `brain logs list`
(alias `ls`) and `brain logs search` share one filter/table/JSON engine,
`brain logs open` is the explicit form of `brain logs [FILE] [--copy]`, and
bare `brain logs` on a terminal opens the interactive `/dev/tty` browser.


### Speculative removal previews

`tasks/removal/pending.rs` owns read-only speculative previews and comparison of
consented effects against an owned fresh snapshot. A transient consent digest
is never serialized into CLI plans or saved operations. CSV comparison includes
the complete before/after rows changed by deletion, while unrelated rows are
excluded; non-CSV edits retain complete before/after content. The execution
context, integration configuration, targets and relationship labels are also
checked. The worker commits a newly rebuilt plan so unrelated received edits
are retained. Existing strict validation and transaction ownership still guard
all writes and external actions.

The native task worker has separate bounded serial lanes for read-only previews
and mutations. A preview can finish while a mutation waits for task ownership;
mutations retain FIFO order. Existing job-scoped projections hide confirmed
pending deletions and restore current authoritative rows on rejection.

## M1 Prompt-Free Trust & Lifecycle Architecture (2026-12-18)

- **Controller & Preparation (`src/agent/controller/`):** `bundle.rs` (backed by descriptor primitives in `bundle/fd.rs`, descriptor-confined removal in `bundle/cleanup.rs`, ownership/reaping in `bundle/owner.rs`, grants in `bundle/grant.rs`, the lock that a grant shares with its hooks in `bundle/grant/boundary.rs`, and revocation with final removal in `bundle/retire.rs`) owns process-scoped `0700`/`0600` launch snapshot bundles under `~/.cache/brain/workspaces/<uuid>/launches/<id>/`, pinning `(dev, ino, uid == geteuid())` at creation and in `try_claim_for_reap_at` before opening `owner.lock` via `openat`, enforcing `openat(O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)` + `fstat` identity re-verification across every cleanup retry and grant/owner operation, enumerating via `nix::dir::Dir`, unlinking via `unlinkat` (including non-regular entries inside recognized subdirs), and unlinking `owner.lock`/`owner.json` only once recognized subdirectories are empty and no unrecognized entries remain; `preparation.rs` validates immutable context, threads one monotonic `Budget` and `CancelToken` across availability, resume, instruction, and trust probes plus the spawn barrier, verifies managed workspace lifecycle scripts and manifest UUID via descriptor-confined `openat` (`O_NOFOLLOW | O_NONBLOCK`) with pre-spawn `VerifiedInputs::recheck` before copying all four scripts into `lifecycle/` at mode `0600`, strips the reserved ambient `BRAIN_LIFECYCLE_DIR`, and cleans up only its own private bundle on drop/cancel without disturbing concurrent launches; `pending.rs` runs availability/resume probing and `Preparation::begin` off the TUI event loop on cancellable `PendingLaunch` workers for Main, Additional, Skill (`BrainPanelState`), and Ordinary/Recovery Receiver (`DurableReceiverRun::{Probing,Preparing,RecoveryProbing,RecoveryPreparing}`) launches, polled nonblockingly on ticks with authority revalidation before spawn; `readiness.rs` enforces the 90 s launch-local `ready` marker bound (using `ReadinessTracker::new_deferred` + `arm_timeout` on turn start so idle promptless Codex tabs never time out before their first turn, and polling with `services.monotonic_now()`), exposes `launch_ready_before_first_turn`, fences readiness tracking and polling by exact launch generation, and maps typed `LaunchFailureStage` values to closed content-free failure categories surfaced through `AgentError::Frontend`.
- **Preflight & Per-Frontend Narrow Trust:** `src/agent/preflight/` enforces direct-command grammar, Mach-O/ELF & verified npm forwarder/runtime checks, descriptor-confined `openat` file verification (`files.rs`), and single-flight `CapabilityCache`. Claude isolates one canonical workspace in a private `CLAUDE_CONFIG_DIR` (`claude/{profile,settings,auth,launch_trust}.rs`) with `claude auth status --json` parity, and puts the user's own rules, skills and plugins back into it (`claude/user_setup.rs`); Codex verifies `codex-cli 0.178.0` or later, accepts a workspace's own Codex configuration only when the user's marks that workspace as trusted, parses TOML losslessly with `toml_edit`, queries `codex app-server` `hooks/list` (`codex/{probe,inventory,trust,launch_trust}.rs`), and emits merged `-c projects={...}` + `-c hooks.state={...}` for only the 4 verified Brain hooks; pi deduplicates `-na`/`--no-approve` and managed `-e` paths, rejects `-a`/`--approve`, and loads `--extension` from the private launch bundle.
- **Reversible Migration & Epoch 2 (`0.121.0`):** `src/startup_migration/prompt_free.rs` is registered as migration #20 with `RUNTIME_COMPAT_EPOCH = 2`, atomically migrating all ready workspaces to `HookLayout::Private` + `.brain/hooks/opencode_brain_plugin.js` (retiring exact baseline `.opencode/plugins/brain.js`) and cleanly reversing on `down` using frozen assets under `src/startup_migration/assets/m1/`.
- **M2 Session-Grant Fence & Epoch 3 (`0.122.0`):** `src/agent/controller/bundle/grant.rs` writes a revocable `0600` `<bundle>/lifecycle/grant.json` and exposes `BRAIN_LAUNCH_NONCE` (stripped from ambient env alongside `BRAIN_LIFECYCLE_DIR`) so the three Python bridges (`agent_session_start_hook.py`, `agent_session_stop_hook.py`, `receiver_observation_bridge.py`) authoritatively verify the non-symlink, single-link, owner-UID `0600` grant, live `owner.lock` kernel lock contention, `role <-> channel` consistency, exact scope/PID/instance/expected-native/mapping lineage (with `binding-receipt.pending.json` crash reconciliation), and nonce inside SQLite `BEGIN IMMEDIATE` (committing SQLite before renewing `BEGIN IMMEDIATE` authority to publish `binding-receipt.json` and `ready`), while the delegated TypeScript bridge (`pi_brain_extension.ts`) pre-filters via `grantIsCurrent` before dispatching to Python. `src/startup_migration/session_grant.rs` is registered as migration #21 (`0.122.0`, `RUNTIME_COMPAT_EPOCH = 3`) with frozen M1 rollback assets under `src/startup_migration/assets/m2/`, bumping `REGISTRY_SCHEMA_VERSION` to `5` (minimal reversible `4 <-> 5` fence preflighted before earlier hook-writing migrations), adding `minimum_settler_epoch` to `PendingMigration`, and advancing `CONTROL_PROTOCOL_VERSION` to `3` with a typed versioned wire envelope that keeps read-only `Snapshot` (including `background_leases` for active `brain habits` servers) cross-version while rejecting incompatible mutating/registration traffic.
- **Change Log (2026-12-19):** Added M2 `0.122.0` revocable launch grants, epoch 3 / protocol v3 / registry schema v5 compatibility fence, and `PendingMigration.minimum_settler_epoch`.
- **Change Log (2026-12-20, M2 Architecture Reconciliation):** Reconciled living architecture claims against the built `feat/multi-tui-m2` implementation: replaced remaining pre-M2 permanent-panel, Main auto-relaunch, `close_user_session`, and disabled Main/Receiver Close-picker descriptions with `AdmissionRegistry`-derived optional panel visibility, `MainHistoryState::{FirstAdoption, ClosedUnbound, Reserved(MainReservation)}`, single-boundary Main requests, `BrainPanelState::all_open_session_rows` (non-Main `SessionTabId` rows alongside static `ShowMainBrainSession`), and shared typed `App::close_session_target(CloseTarget)`; documented `skill_session/signal/{mod,slot}.rs` TUI-only `0600` `.slot` registration, `O_NOFOLLOW` + exclusive `fs2` revalidation, `record_done_authorized` atomic no-replace publication, and cross-process `retire_slot`; documented deferred manual retirement cleanup (`deferred_main_retire`, `deferred_additional_retires: BTreeMap<String, DeferredAdditionalRetire>`, `RetainedFailedController`, and `locked_session_for_instance_checked`); reconciled background receiver split visibility when admitted into an empty panel and exact Claude `2.1.345 (Claude Code)` private-profile build gating; and documented D64/D66 durable receiver uncertain-launch retention and fencing (`DurableReceiverRun::LaunchCleanupPending`, `Db::fence_uncertain_ordinary_launch`, `Db::terminalize_uncertain_receiver_launch`, shutdown-before-fence ordering, `cleanup/rotated_stale.rs` post-fence `P -> N` dead-PID detection, and Branch 2 `'fork'` / `recovery-native-session-unavailable` isolation).
- **Change Log (2026-12-21, M2 v0.122.50 Final Polish):** Added explicit per-generation `MainReadiness` gating in `BrainPanelState` / `PendingLaunchTable`, intra-loop readiness re-checks in `App::drain_main_requests()`, deferred 90 s readiness timeout arming for idle promptless Codex and cold fresh OpenCode launches (`ReadinessTracker::new_deferred` + `arm_timeout`), deterministic `services.monotonic_now()` readiness polling, immediate `main_requests` discard and `AgentError::Frontend` remedy reporting on `ReadinessState::{TimedOut, ExitedBeforeReady}` (with single-pass settlement on concrete exit), and `AdmissionRegistry::advance_main_generation` to keep reused Main handles generation-aligned.
- **Change Log (2026-12-23, M2 v0.122.69):** `LaunchBundle::create` waits for its new `owner.lock` instead of failing on `EAGAIN`. Every preparation reaps first, so a concurrent launch (a two-session restore) could hold that lock for a moment and leave Main unopened.
- **Change Log (2026-12-24, M2 v0.122.70):** Explicit Close on a visible receiver recovery tab whose durable run is still `RecoverySpawned` now resolves that exact spawned attempt in `src/tui/app_brain/receiver/cancel_spawned_recovery.rs`: a tab held by the post-allocation owner check cancels its job once (or reports deferred uncertainty while the store is unavailable), and a tab in tabbed cleanup retries the fenced shutdown instead of reporting `AlreadyClosed`.
- **Change Log (2026-12-24, M2 v0.122.71):** A reserved Main reopen that fails at spawn no longer releases the reservation's native lock. Reusing the reservation claims nothing, so its cleanup kind is `ManualCleanupKind::ReservedReuse` (`src/tui/state/brain/pending/retired.rs`), a no-op on the launch path and in the deferred retained-controller cleanup (`src/tui/app_manual_session/{launch,pending}.rs`); the lock stays until TUI quit.
- **Change Log (2026-12-24, M2 v0.122.72):** Closing a skill session whose shutdown fails or leaves pending cleanup now reports `session could not close: {detail}` in the status error, as Additional close does. The unstopped controller stays retained and still blocks duplicate launches (`src/tui/app_skill_session/lifecycle.rs`).
- **Change Log (2026-12-24, M2 v0.122.73):** A tabbed owner-lost cleanup whose later step (artifacts, establish, or acknowledgement) defers after its tab is removed now records `CleanupTabRemoved` (`src/tui/receiver/run.rs`) instead of keeping `PostAllocationOwner` on the removed tab, so the retry finishes cleanup rather than wedging the receiver's run slot (`src/tui/app_brain/receiver/recovery_launch/effects/cleanup.rs`).
- **Change Log (2026-12-24, M2 v0.122.74):** `LockedInstall` unlocks explicitly on drop. A subprocess spawning on another thread held a copy of the descriptor until exec, so a released skills install lock could still report busy and refuse a concurrent launch preparation.
- **Change Log (2026-12-24, M2 v0.122.75):** A reserved Main whose transcript is missing reopens fresh, and once the fresh session replaces Main's mapping its reservation is dropped to `MainHistoryState::FirstAdoption` (`src/tui/app_manual_session/launch.rs`). A failed spawn no longer leaves a reservation that quit checked-releases with `MappingNotFound`.
- **Change Log (2026-12-24, M2 v0.122.76):** The concurrent-reaper bundle tests run their attempts through `with_concurrent_reapers` (`src/agent/controller/bundle/tests.rs`), whose drop guard stops the reapers when an attempt panics. A panicking attempt now propagates instead of leaving the thread scope joining reapers that never stop.
- **Change Log (2026-12-24, M2 v0.122.77):** Close on a live recovery tab, spawned or active, whose attempt the store reports as stale or already terminal now returns `DeferredError` and keeps the run. It no longer reports `AlreadyClosed` while the tab and child are still alive (`src/tui/app_brain/receiver/cancel.rs`, `src/tui/app_brain/receiver/cancel_spawned_recovery.rs`).
- **Change Log (2026-12-24, M2 v0.122.78):** A skill session close whose shutdown fails no longer logs `skill session tab closed`, and a completion whose close fails no longer flashes `✓ … complete` beside the error. `close_skill_session` now returns whether the close succeeded (`src/tui/app_skill_session/lifecycle.rs`).
- **Change Log (2026-12-24, M2 v0.122.79):** `LockedInstall` owns the skills install lock before its second validation, so a failed revalidation after locking releases it explicitly. A descriptor copy held by a subprocess no longer keeps the lock busy after that failed acquisition (`src/skills/install_transaction/identity.rs`).
- **Change Log (2026-12-24, M2 v0.122.84):** The features description of a completed skill session now covers a failed shutdown.
- **Change Log (2026-12-24, M2 v0.122.83):** Dropping an exited receiver tab after its cleanup authority is gone now reconciles the Brain panel, so focus leaves a panel it emptied.
- **Change Log (2026-12-24, M2 v0.122.80):** Cleanup that removes a receiver tab now reconciles the brain panel afterward, so closing the last receiver tab moves focus off the emptied panel instead of leaving the next key swallowed (`src/tui/app_brain/receiver/recovery.rs`).
- **Change Log (2026-12-24, M2 v0.122.81):** Tests pin the retained `ReservedReuse` cleanup: a reserved Main whose spawn and shutdown both fail is retained, and its deferred drain keeps the reservation lock until quit (`src/tui/app_brain/tests/manual_session/reopen.rs`). The owner-loss Close test asserts the exact `Canceled` outcome instead of only "not `AlreadyClosed`" (`src/tui/app_brain/tests/receiver_recovery_spawned_close.rs`).
- **Change Log (2026-12-24, M2 v0.122.82):** `docs/data-model.md` records that an explicit Close whose store cancellation returns a cleanup effect moves a `RecoverySpawned` run to `CleanupPending`, which keeps its tab and exact effect until cleanup is acknowledged.
- **Change Log (2026-12-21, M2 v0.122.56 Hardening):** Documented `src/pty_pane/shutdown.rs` (non-reaping leader-exit observation via `kqueue` / `waitid(WNOWAIT)`, zombie PID/PGID pinning, explicit `group_drained` tracking across early-leader-exit and timeout retries, post-drain reaping, and safe `Drop`) and `src/agent/controller/bundle/{fd,cleanup}.rs` (descriptor-confined `(dev, ino, uid)`-pinned cleanup, owner, and grant boundaries using zero-`unsafe` `openat(O_NOFOLLOW)`, `fstat`, `nix::dir::Dir`, and `unlinkat`).
- **Change Log (2026-12-21, M2 v0.122.57 PTY Drop Reaping & Linux Clippy):** Updated `src/pty_pane/shutdown.rs` and `src/pty_pane.rs` so `PtyPane::drop()` clears `pinned_pgid` / `child_pid` / `killer` after signaling and hands slow-exiting leaders (> 50 ms `DROP_REAP_GRACE`) by value to the running observer thread's `ReapHandoff` slot (with a post-publish check and detached fallback reaper if the observer already exited), attached the non-reaping observer immediately after `spawn_command`, and resolved Linux `clippy -D warnings` lints in `shutdown.rs`.
- **Change Log (2026-12-22, M2 v0.122.60 Shutdown Starting-Exclusion & OpenCode Interactive Readiness):** Updated `BrainPanelState::owned_manual_session_ids()` (`src/tui/state/brain.rs`) to exclude `AdmissionPhase::Starting` entries (which have not yet registered or claimed a SQLite row) while preserving `MainHistoryState::Reserved(_)` lock release on orderly shutdown; and updated `scripts/opencode_brain_plugin.js` + `scripts/agent_session_start_hook.py` so fresh interactive OpenCode launches bind SQLite and `binding-receipt.json` immediately on `session.created` (`"ready": false`) and defer `lifecycle/ready` until `session.status` reports `busy` (or assistant turn start / pre-stop `session.idle`), preventing queued PTY follow-ups from being cleared during OpenCode's Home-to-session navigation transition.
- **Change Log (2026-12-22, M2 v0.122.61 Migration Digest Recognition & OpenCode `/new` Serialization):** Extended `src/startup_migration/prompt_free/transition.rs` (`recognized_digests.rs`) to recognize prior shipped `0.122.x` SHA-256 digests per managed script during startup-migration verification and legacy/reverse cleanup while still failing closed on unrecognized edits and symlinks; and hardened `scripts/opencode_brain_plugin.js` with single-active `currentRootSessionID`, one-shot launch-level `readyPublished`, serialized root start-hook execution across session IDs, and unified trimmed `resumeSeed` truthiness so `/new` rotations cannot leave stale deferred-ready entries that rotate SQLite or `binding-receipt.json` backwards.
- **Change Log (2026-12-25, v0.124.0 OpenCode Removal):** Brain runs Claude, Codex, and pi. The OpenCode adapter, plugin, probes, and session discovery are gone, along with the controller seams only it used (`resume_candidate_exists_with`, `resume_candidate_exists_pinned_with`, `can_resume_response_session_pinned`) and the start bridge's deferred-ready path. `src/startup_migration/opencode_removal.rs` is migration #22 (`RUNTIME_COMPAT_EPOCH = 4`): it removes the installed files, archives saved sessions (`src/state/retired_frontend.rs`), and clears the env values; `down` restores the exact 0.123.1 state. Older migrations keep their frozen OpenCode assets, because their `down` paths still write them for the releases that expect them.


**Hook integration**

Controller preparation writes grant 2
with the captured TUI and exact boot-record identity. The standalone start and
stop hooks share parity-checked ownership helpers for checked existing-record
opens, claiming, revision-guarded binding/rollback, and content-free refusal.
The pending workspace transition contains the original versioned binding proof
and a unique attempt ID, including same-conversation retries. Publication and
compensation recheck the original grant and exact pending attempt under workspace
authority; recovery preserves the original proof for ownership maintenance.
A separate private refusal-file lock serializes publication and removal of only
the notice predating that Start; no database lock is acquired while holding it.
Stop reconciles that proof under exact grant/workspace authority before ownership protection, keeping
workspace-before-ownership lock order even when the record is lost. Damaged
claim metadata permits only exact receipt continuation; all ownership writers
reject it inside their transactions. Record opens and identity rechecks also
require a real owner-only immediate parent directory and private regular file.
If workspace open, setup, or transaction start fails, Stop closes any connection before separately claiming or refusing the turn's
ID. That protective attempt cannot reconcile pending proof or publish completion.
Start rechecks a failed switch against the same live launch and its captured
claim. The launch revision also advances on rename and delayed process updates.
For refusal checks, a final receipt proves the binding at the claim revision
or, after binding, while that launch still owns and names the conversation.
Only exact revision equality authorizes maintenance to release a prior claim.
Manual/receiver and skill paths retain their different receipt/bind write orders. pi forwards successful
empty-text settlements once for ownership protection without publishing an answer.
pi and delegated receiver bridges accept the same grant version.

- **Change log (2026-12-29, 0.125.0)** Migration 23 installs the ownership
  bridges and reverses to the four frozen 0.124.0 assets. The TUI and hook
  sections now describe production registration and grant 2. The compatibility
  epoch is 5 and the control protocol is still 3.
- **Change log (2026-12-29, 0.125.1)** Migration 23 checks required
  replacements across roots, preserves uncertain ownership evidence and
  respects pending migrations on direct rollback. Epoch 5 still starts at 0.125.0.
- **Change log (2026-12-29, 0.125.3)** Migration 23 checks actual ownership
  relationships, ownership removal and mandatory stamp writes before rollback.
  Reconciliation repairs missing settings and modes even with current scripts.
- **Change log (2026-12-29, 0.125.4)** Migration 23 checks inherited macOS
  ACLs for temporary files, missing directories and ownership journals.
  Ordinary stamp and initial ownership failures remain retryable.
- **Change log (2026-12-29, 0.125.5)** Migration 23 checks the effective
  access needed to reopen managed files and respects a temporary file's
  own delete grant. Startup retries an interrupted empty record under lock.
- **Change log (2026-12-29, 0.125.6)** Migration 23 checks prospective
  guard requests, journal access and actual SQLite write access before
  recovering the original launch snapshots.
- **Change log (2026-12-29, 0.125.7)** Migration 23 checks for conflicting
  SQLite readers and writers on the recovery connection before requesting
  any stops. It rechecks the original record after releasing the lock.

- **Change log (2026-12-29, 0.125.8):** Connected workspace recovery, the machine clear pass, versioned receipt maintenance, worker lock reaping, health notices and start gates. Kept pending receiver preparation custody during record loss.
- **Change log (2026-12-29, 0.125.9):** Moved absent receiver cleanup off the event loop, including ownership protection. Revalidated its sampled workspace state before file effects and acknowledgement, and retained cancellation and retry authority.

- **Change log (2026-12-29, 0.125.10):** Connected Task 11 refusal handling. `agent/controller/refusal.rs` reads the actual hook report and compares publication identity under the shared hook lock. `tui/app_ownership/refusal.rs` performs record checks off-thread and fences results by launch identity, receipt, report, and admission; `stop.rs` applies role-specific stopped-tab and reopen behavior. `tui/state/brain/stopping.rs` retains complete suspended controller slots and performs shutdown off-thread, keeping cleanup retry custody and restoring receiver metadata for its existing exit policy. Restoration checks the exact handle, kind, Closing phase, and vacant destination before mutation; stale slots remain retained for orderly cleanup. Receiver quit first cancels absent-cleanup, answer-delivery, and start-notice workers, then waits for pending refusal shutdown before file cleanup. Cancellation remains unconditional when unfinished shutdown defers cleanup. A disconnected judgment worker retries on a later tick without granting the file stop authority. `AdmissionPhase::Stopped` and `StoppedNote` retain the tab without an agent. Existing Retry failed session is also the stopped manual tab's Enter action.

- **Change log (2026-12-29, 0.125.12):** Refusal polling returns an unsuppressed candidate. The UI acknowledges suppression only after its publication/admission/controller checks and a successful transfer into retained shutdown custody. A report replaced or removed between poll and application, including a new publication with identical payload, remains eligible for another record-checked judgment. This preserves the existing role-neutral shutdown and cleanup retry path.

- **Change log (2026-12-29, 0.125.13):** Task 12 advances shared control to protocol 4 with read-only ownership validation, private registered-TUI projections and draining leases. Epoch 5 and its 0.125.0 threshold remain unchanged.

- **Change log (2026-12-29, 0.125.14):** A root that became a symlink after setup blocks commands only when a managed file or the registry has to be written, as before 0.125.0. Local routes bind to one registration rather than to receiver authority, status counts a draining lease as not accepting, and refused registrations are logged with their cause. Corrected who removes expired leases.

- **Change log (2026-12-29, 0.125.15):** The check for symlinked or foreign workspace roots moved to `startup_migration/ready_roots.rs`. It now covers every file a start may write except bundled skills, decides per root instead of for all roots at once, and names the file and the remedy. The log line for a refused registration holds only the short message and the record's own detail, neither of which names a file.

- **Change log (2026-12-29, 0.125.16):** A symlinked or foreign root with a missing `.brain`, `.claude` or `.codex` directory gets the refusal that names the cause and the remedy, because `ready_roots.rs` looks at the root before it checks any destination. Corrected how the skill refresh treats a symlinked root.

- **Change log (2026-12-29, 0.125.17):** A quit stops new messages first and unregisters only after its agents have stopped and their claims are settled. `HeartbeatWorker` tells the TUI whether the server has it, and `App::receiver_may_start` holds new receiver work until it does.

- **Change log (2026-12-29, 0.125.18):** `server/control/server/rejection.rs` words every log line about a refused control request. A refusal by the lease table has a fixed reason per `LeaseError`, and its message no longer holds a lease or ingress ID, so neither the server's log nor the TUI's does. Refused `brain habits` registrations and registrations that the lease table refuses are logged too.

- **Change log (2026-12-29, 0.125.19):** Corrects 0.125.17: a job that was being prepared when the server disappeared is no longer kept, because its claim and launch deadline ended during the outage. `tui/app_brain/receiver/hold.rs`, `tui/receiver/runtime/hold.rs` and `state/receiver/store/claim/hold.rs` give it back without a counted attempt, or renew its deadlines while the ownership record is lost. A `StopIngress` that the server did not confirm is repeated by the heartbeat worker. `ControlRequest::op` names every refused control request in the server's log.

- **Change log (2026-12-29, 0.126.0):** `brain server release`, the palette's **Clear a stuck session** and `brain killall` call `Home::{stuck,release,clear_all}`. The palette does it on a worker (`tui/app_ownership/clear.rs`), and `App::show_clear_step` shows each result. `logging::redact_argv` shortens the session ID of `brain server release` to 8 characters.

- **Change log (2026-12-29, 0.126.1):** `Clearing` also remembers whether a key came after the command, which keeps the stuck-session picker closed, and which error banner the command left, which its next success removes. `killall::clear_conversations` takes its `Home` and output, so it is tested without `brain killall`.

- **Change log (2026-12-29, 0.127.0):** `brain server status` reads the ownership record through `Home::report` and renders it with `ownership/report.rs`, with `--json`. `command/server/status.rs` replaces `server::lifecycle::status`, which showed only the lease count.

- **Change log (2026-12-29, 0.127.1):** `brain server status` reports a server that answered its snapshot as running even when the TUI list fails, reports registration as unknown for a server of another version, and colors only a terminal stdout.

- **Change log (2026-12-30, 0.128.9)** Corrected manual restore to check the saved conversation's ownership when the frontend declines resume.

- **Change log (2026-12-30, 0.128.14):** Reconciled the M3 ownership module map and authority diagram with the implemented read-only report, corrected the receiver hold module map, and recorded the actual status and output contracts.

- **Change log (2026-12-30, 0.128.15):** Operational Start failures retain acquired claims and close workspace transactions before exact grant/revision revalidation and content-free failure publication. Failed compensation retains pending binding evidence. Refusal judgment requires current final binding proof before dismissing an owned but incomplete operational failure, and final application rejects changed receipt evidence.

- **Change log (2026-12-30, 0.128.16)** Corrected the refusal checks for tab renames and delayed process metadata during and after binding. Claim release still requires the exact revision.

- **Change log (2026-12-30, 0.128.17):** Retained ownership handles and both lifecycle hooks now require the original boot authority note at every record check. Hooks derive its location from the existing grant path, preserving grant compatibility and exact already-bound completion.

- **Change log (2026-12-30, 0.128.18):** Capped Rust witness notes at 8192 bytes, matching the hooks, with a limit-plus-one read that also rejects growth after metadata inspection.

- **Change log (2026-12-30, 0.128.19):** Shared claim structure, value, and orphan validation now guards operational read snapshots and mutation transactions. Corrected the final-spawn description: it performs this integrity scan once before its exact indexed comparison. Final recovery stop authorization and clearing each revalidate after process probes, so later damage cannot authorize either action.

- **Change log (2026-12-30, 0.128.21, partial F49 repair):** Palette receiver status now runs on a worker with cancellation and one latest queued request. Never-spawned lease drop only enqueues, and cleanup no longer holds the queue mutex while waiting on the record. Interactive title/reservation changes and spawn/close ownership transitions remain for the next corrective unit; this checkpoint does not complete F49.

- **Change log (2026-12-30, 0.128.22, partial F49 repair):** Title mirroring and interactive reserved-Main release now enqueue exact originating nonces for checked background updates. Retirement retries and refused-stop completion preserve Main’s original nonce. Spawn and interactive close ownership waits remain for the next unit; F49 is not complete.

- **Change log (2026-12-30, 0.128.23, partial F49 repair):** Manual and Skill close, bulk manual close, and retained-controller retries use non-waiting ownership transitions while keeping controller and launch custody. Contention is pending work, without a false failure banner; final ordered shutdown keeps the waiting path. Receiver cleanup and final spawn/launch-error handoffs remain for later F49 units.

- **Change log (2026-12-30, 0.128.24, partial F49 repair):** Existing receiver cancellation, answer, child-exit and retained launch/recovery cleanup states now use immediate ownership shutdown. Exact tab/job/instance comparisons are shared with ordered shutdown. Pending controller queues retain custody until checked cleanup succeeds; final receiver quit explicitly selects the waiting answer-controller drain. Raw removal and initial failure/replacement handoffs, plus final spawn transitions, remain outstanding.

- **Change log (2026-12-30, 0.128.25, partial F49 repair)** Main and Additional now issue one final spawn off the UI thread. Updated the controller and manual tab flow for cancellation, exact retained cleanup, checked reservation rotation and ordered quit. Skill and receiver issuance, raw receiver removal and manual retry or replacement stops remain separate work.

- **Change log (2026-12-30, 0.128.26, partial F49 repair)** Skill final spawn now uses the shared controller worker. Updated admission checks, early completion, exact signal retirement before shutdown waits, and cleanup retries. Receiver issuance, raw receiver removal and manual retry or replacement stops remain separate work.

- **Change log (2026-12-30, 0.128.27, partial F49 repair)** Ordinary receiver rejection before controller preparation no longer drains unrelated abandoned ownership claims on the event loop. Transport stop, exact workspace-registration cleanup and retry ordering stay unchanged. Receiver issuance, raw removal and manual retry or replacement stops remain separate work.

- **Change log (2026-12-30, 0.128.28, partial F49 repair)** Ordinary Email and SMS final spawn runs on the shared controller worker. Added issued cancellation, claim renewal, checked tab installation and retained shutdown for initial failures. Recovery issuance, removal of already active receivers and manual relaunch work remain separate.

- **Change log (2026-12-30, 0.128.29, F49 guard repair)** Restored typed call-graph edges through ordinary issuance and its worker. The guard checks the exact preparing-to-spawn path and audits forbidden operations inside both bodies. Launch behavior and the remaining F49 scope are unchanged.

- **Change log (2026-12-30, 0.128.30, partial F49 repair)** Recovery Email and SMS launches now issue the controller worker. Documented the Starting and Live admission checks, cancellation, deferred activation and shutdown custody. The dispatch guard traces both receiver paths through final spawn.

- **Change log (2026-12-30, 0.128.31, partial F49 repair)** Active ordinary receivers now use checked interactive shutdown on lost ownership or polling identity. Pending stops retain their controllers and attachments, and a late cleanup fence can take over even when the first stop succeeds.

- **Change log (2026-12-30, 0.128.32, F49)** An explicit Main open survives ownership contention during retirement of its exited child. Documented the admission, lease and navigation checks and corrected the Main close description in the integration guide.

- **Change log (2026-12-30, 0.128.33, F49)** Corrected the pending-stop contract: simultaneous workspace grant-revocation failure and machine contention retains cleanup custody while returning the genuine error. Initial and already-deferred Main opens both end without a replacement launch; pure contention keeps its existing continuation.

- **Change log (2026-12-30, 0.128.34, F64)** Reused the guarded workspace lock reaper on palette clearance, maintenance, saved manual preparation, and free-conversation refusal judgment. Documented worker ordering, post-reap refusal checks, and separate workspace error feedback.

- **Change log (2026-12-30, 0.128.35, F64)** Limited workspace lock worker diagnostics to the operation and failure stage. The guarded reaper's own failure log is also content-free.

- **Change log (2026-12-30, 0.128.36, F64)** Pending launch failure diagnostics record the tab role and generation. The exact saved target stays in admission and retry state.

- **Change log (2026-12-30, 0.128.37):** Reconciled the manual and receiver issuance maps, unused-preparation cleanup, guarded workspace lock reaping, and the session-lock rule with the accepted implementation. Also corrected receiver registration identity, Skill completion under contention, cleanup-before-retry descriptions, historical test status, and the managed startup-migration write scope in companion documents.

- **Change log (2026-12-31, 0.128.38, F21 and F34)** A recorded launch conversation without its exact claim is now a damaged record at every Rust and hook boundary. Both hooks validate stored values and references, not only claim keys, before any ownership write. Previously a hook could claim from a record that Rust refused, and a deleted claim made a running conversation look free.

- **Change log (2026-12-31, 0.128.39, F47)** Every ownership transaction now requires the exact single ID inside the record, as opening it does. Previously a connection opened earlier kept reading, claiming and settling after `meta` was changed, emptied or duplicated, and opening accepted a second `meta` row.

- **Change log (2026-12-31, 0.128.40, F58)** A lifecycle hook no longer holds the workspace writer or a skill's grant lock while it waits for the machine ownership record. It makes short tries, releases the lock between them, and checks the grant and registration again each time. Previously one busy record could stall a tab close or the receiver tick for the hook's whole wait. A Skill Stop now claims under the skill's grant lock; before, its claim could follow a revocation.

- **Change log (2026-12-31, 0.128.41, F58 follow-up)** A Stop that waits for the machine record now remembers the first grant it read and stops if that grant is replaced, as Start does. Previously a new grant generation between two tries still let it claim, and a manual Stop also published its answer and receipt under the new grant.

- **Change log (2026-12-31, 0.128.42, F58)** Stopping a launch from the event loop no longer waits for the lock its hooks share with grant revocation, at either of the two revocations. A held lock keeps the controller, bundle, lease and registration for a later tick, without stopping the agent early or twice. It has its own error type, so real workspace failures are still reported. An ordinary receiver launch is not fenced while its grant's lock is held busy. Previously, at the grant revocation, one busy `state.db` writer could stall a tab close, a deferred Main open or a receiver tick for five seconds. Other `state.db` writes on those paths can still wait. Added `controller/stop.rs`, `bundle/retire.rs` and `bundle/grant/boundary.rs`.

- **Change log (2026-12-31, 0.128.43, F58/F69)** A Start hook that gives up binding its session now logs which lock stayed busy. The description of receiver launches interrupted by a lost registration, and of the receiver fence, now matches the code.

- **Change log (2026-12-31, 0.128.45, F58)** A lifecycle hook that waits for the machine ownership record now looks at it without the workspace writer or a skill's grant lock, and takes that lock back only once the record looks free, its grant changed or its wait is over. Previously each waiting hook took the lock back every 120 ms. Hooks of several tabs then filled one another's gaps, and an idle receiver tick could stall for a second or more.

- **Change log (2026-12-31, 0.128.48):** Moved ownership status rendering into `ownership/report/render.rs`. The report schema and the terminal output are unchanged.

- **Change log (2027-01-01, 0.128.59, F58)** A lifecycle hook now limits each short try at the machine ownership record by elapsed time. SQLite's timeout counts only the sleeps it asks for, and macOS stretches those for low-priority processes such as everything under an SSH login. A 25 ms try then kept the workspace writer or a skill's grant lock for about 200 ms, and several waiting hooks stalled an idle receiver tick. Lock order, retries, total waits and outcomes are unchanged.
