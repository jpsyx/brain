# Testing

Installer contract tests execute the real shell parser and filesystem
replacement against isolated directories. Controlled version-reporting binaries
and a no-op Cargo boundary keep upgrade, downgrade, fresh-install, and
same-version migration ordering independent of builds and machine state. Named
installation repeats those migration checks and verifies exactly one requested
executable; help and invalid arguments are checked with no tools on PATH and
must leave the destination untouched.

> **Iron law:** No production code lands without a failing test written
> first. See [AGENTS.md](../AGENTS.md) → "Red/Green TDD" for the contract.

## Red/Green/Refactor — the loop we actually follow

1. **RED.** Write the smallest test that captures the next behavior.
   Run it. Watch it fail (compile error or assertion). A test you never
   saw fail proves nothing.
2. **GREEN.** Write the simplest production code that turns *that* test
   green. Don't add behavior the current red test doesn't demand. Don't
   widen the test surface between red and green.
3. **REFACTOR.** With the bar green, clean up names / structure / dupes.
   Re-run to stay green.

Then the next red. The point of red-first isn't ceremony: it's that a test
which has never failed isn't known to test anything. If a bug ships, the
first move is a failing test that reproduces it, *then* the fix.

## What we test

- **Pure decision logic.** `paths::parse_config_root` (every JSON
  branch), `paths::expand_tilde_with_home`, `open_target::is_textlike`
  (text vs blob, case-insensitivity, extensionless), `finder_target`,
  `open_target::is_markdown` (strictly `.md`) and `pdf_output_path`
  (colocated same-stem `.pdf`).
- **Command-to-runtime ownership.** `TaskViewOptions::from(&Cli)` is tested
  after mutating and dropping the source clap DTO, proving task-view filters
  and display state are owned runtime data. `tests/tui_construction_boundary.rs`
  rejects an `App` lifetime, a retained task clap DTO, the obsolete receiver
  launch parameter, or any `run_tui` shape other than one owned `TuiLaunch`.
  It also requires startup acquisition and assembly to live in
  `runtime/builder.rs`, leaving `runtime/mod.rs` focused on execution and
  teardown, and rejects a TUI-root `PanelSide` re-export.
- **TUI dependency ownership.** `tests/tui_dependencies_architecture.rs`
  scans every production TUI source while identifying inline and external test
  modules. It rejects root `crate::tui::*` imports, production sibling
  `use super::*` imports, and
  wildcard child re-exports from `tui/mod.rs`. The token-aware fixtures cover
  direct and grouped use trees, arbitrary `pub(...)` visibility, whitespace,
  and nested groups. They distinguish `App<'a>` lifetimes from character
  literals. The suite also pins the lifetime-free App, sole overlay and
  receiver owners, and one-request `run_tui` boundary, and proves an external
  `#[cfg(test)] mod tests;` is classified as test code rather than production.
- **Terminal lifecycle ownership.** `tui::runtime::terminal` drives the real
  acquisition and restoration state machine through a headless recording
  operations seam. Failure injection covers rollback at every fallible setup
  boundary, including a possibly partial alternate-screen/mouse write. The
  tests pin normal cleanup order, optional keyboard-pop omission, cursor
  restoration, and idempotent repeated restoration. Scripted fail-once cleanup
  failures prove restoration continues through every armed step, returns the
  first required error, clears successes, and retries only failed capabilities.
  They also prove optional keyboard-pop failure stays best-effort and cannot
  replace an event-loop error, required cleanup retains its prior precedence
  when both paths fail, and `Drop` completes without panicking. None opens
  `/dev/tty`.
- **TUI process lifecycle and recurring order.** `tui::runtime::shutdown`
  tests a pure acquisition/shutdown state model. It pins singleton, receiver,
  server, terminal, App, and background-service acquisition; idempotent
  teardown; server-before-agent shutdown; periodic-puller and watcher drop;
  session-lock release; terminal restoration; and singleton ownership through
  final runtime drop. `tui::runtime::tick` pins the production-used order for
  exited-panel task refresh, heartbeat health, skill sessions, receiver, sync
  status with conditional task refresh, and the triage gate with conditional
  task refresh. Its refresh-stage test pins logical-day advancement, task
  reload, conditional rollover triage, and reporting. The event-update
  classifier verifies input filtering. Whole-shell agent tests also prove that
  every controller is attempted once and shutdown errors are returned to the
  runtime for logging. These tests use no sleeps or terminal.
- **Workspace CLI decisions.** Clap and binary tests cover every placement of
  the raw `--workspace/-w` selector, including after delegated task positionals,
  the long equals form, the `--` terminator, and duplicate/missing-value errors,
  plus the complete optional-value management grammar.
  `workspace::command::mutate` tests tilde/relative root normalization and each
  registry-only decision, including a removal variant with no filesystem path
  or delete operation. Hermetic CLI tests force first/later create persistence
  failures and assert exact registry preservation plus preservation of every
  invocation-created root-chain path with actionable manual cleanup. A
  filesystem release barrier starts multiple compiled-binary writers together
  and asserts every successful registration survives. Store tests cover typed
  lock timeouts plus abrupt-exit recovery of a zero-length schema-free lock
  artifact. Provision seams inject partial creation and a replacement path,
  then assert no created directory is removed, only invocation-created paths
  are listed, and the original error remains recoverable through its source
  chain.
  Duplicate same-record aliases are checked case-folded with byte preservation.
  `workspace::command::prompt` tests which missing values require `/dev/tty`,
  plus EOF cancellation, required-value retry, optional blank names,
  multi-answer collection, and contextual read/write failures through injected
  `BufRead`/`Write` seams. Registry-only preflight tests snapshot legacy env and
  pointer bytes plus the complete root/config trees across create/attach EOF,
  prove migration is never called after cancellation, and prove complete flag
  forms perform no terminal IO. The real `/dev/tty` opener stays thin.
- **Workspace bootstrap and readiness.** An exhaustive pure invocation table
  proves every route is `None`, `InternalNoPrompt`, `RegistryOnly`,
  `ReadOnlyWorkspace`, or `ReadyWorkspace`. Manifest tests reject unknown
  fields and schema/version
  incompatibility, and UUID disagreement. Injected `BufRead`/`Write` tests
  prove interactive repair persists and continues the original command, while
  compiled headless tests prove the exact repair commands and that no terminal
  prompt is attempted. Create/attach tests cover manifest ordering/adoption,
  invalid and colliding identities, registry-byte preservation, and manifest
  survival when later registry persistence fails. The first-create regression
  explicitly proves that create leaves `local_user_id` empty and the next
  ordinary command is the setup boundary.
- **Workspace runtime isolation.** `tests/workspace_runtime_isolation.rs`
  is a small integration entry point with cohesive `portable_stores`,
  `runtime_state`, and `env_identity` modules plus shared fixture support. It
  constructs two records and contexts under one temporary home, then performs
  real selected writes through env/config/personalization, session response,
  state DB, TUI and sync locks, sync Journal, Reporter current state/log, and
  CSV-baseline APIs. It snapshots the peer registry record plus portable and
  runtime file trees byte-for-byte, repeats selected writes after changing the
  default, and tests same-name/different-UUID rejection. Focused tests also pin
  alias-to-canonical detached sync arguments after alias removal/default change,
  detached expected-UUID propagation and bootstrap mismatch refusal,
  the typed actor integration env, selected reindex `BRAIN_ROOT`, and
  request-UUID habits GET/POST isolation.
- **Sync runtime path contract.** `tests/sync_workspace_paths.rs` directly
  separates every sync artifact for two fixed UUIDs, holds both workspace locks
  concurrently while rejecting a second same-UUID acquire, and proves journal
  rows and current state are invisible through the peer workspace's paths.
  The gated real-rclone helper in `tests/sync_local.rs` uses the production
  UUID-derived workdir and reporter paths, so transport coverage cannot drift
  back to an adjacent test-only cache.
- **Remote sync identity contract.** `sync::identity` unit tests exhaust the
  pure absent, matching, mismatched, malformed, and incompatible decisions and
  an injected rclone boundary pins probe/publication/read-back ordering.
  `tests/sync_workspace_identity.rs` composes two selected records, proves
  cross-workspace refusal before every data command for sync, repair, and
  check, and uses a gated local-rclone remote to verify exact setup publication
  and read-back. `tests/sync_local.rs` starts from matching manifests so the
  transport suite exercises the production gate.
- **Composed multi-workspace acceptance.**
  `tests/multi_workspace_acceptance.rs` is one orchestration-focused scenario
  over two temporary workspaces. It reuses the real schema-v2 registry,
  portable users, UUID caches, TUI and sync locks, shared-server leases,
  authenticated SMS routing, task script, UUID CSV merge, triage flag, access
  policy, capability resolution, and `AgentController` launch boundary. The
  only doubles are the provider request and agent transport at external
  process edges. Claude, Codex, and pi produce selected-root launch specs;
  ratatui, PTYs, and live agent providers never start. Lifecycle waits use
  bounded polling or channels, not fixed sleeps.
- **Workspace documentation contract.** `tests/workspace_docs.rs` runs the
  compiled binary's root, workspace, and nested alias help, then checks only
  stable command names and selector spellings against the current README/docs.
  It also pins the registry, portable manifest, and UUID-cache locations;
  rejects command-like instructions that write structural `root` through
  `brain env`; and requires the prompt-based/non-sandbox disclaimer plus the
  invariant that changing the default workspace never changes access mode. It
  deliberately avoids snapshots and punctuation-heavy prose.
- **Lifecycle integration.** `tests/hook_integration.rs` plus its focused
  `hook_integration/{atomic,installer}.rs` modules run the real Python
  generic session-start bridge against a temporary SQLite DB and the real shell installer
  against temporary homes/roots. They cover the typed workspace/actor
  identity plus session attribution contract, selected-root argument and
  `BRAIN_ROOT` precedence, working-directory-independent commands for every
  frontend, actor-scoped Claude,
  Codex, and pi rotation, atomic target-claim serialization, rollback and retry after
  an injected mutation failure, equal opaque IDs with conflicting immutable
  attribution, schema-v2 row preservation, and malformed/ambient no-op
  behavior. The hook-installer
  unit tests live in `src/command/server/receiver/hooks/tests.rs`; they pin the
  exact workspace-local Claude and Codex JSON command schema, execute the
  actual configured start and completion commands as one attributed lifecycle, and
  prove stale deployed scripts are refreshed. A regression test runs the real
  session-stop bridge on a payload with **no** `last_assistant_message` but a
  `transcript_path` present and proves it still publishes the response artifact
  by recovering the final assistant text from the transcript — delivery must
  not hinge on that one optional field. Further unit tests prove locked
  concurrent JSON mutations retain both workspace registrations and unrelated
  settings, always leave parseable JSON, and preserve original bytes when an
  atomic replacement fails. TUI setup tests prove a held workspace singleton
  prevents hook refresh.
  `tests/startup_migration.rs` runs the compiled binary to prove an ordinary
  command removes only Brain-owned global lifecycle entries across Claude,
  Codex, and OpenCode's old global plugin; installs all three workspace integrations into every
  existing configured root; proves every legacy workspace hook path forwards
  to the new start or stop hook for already-running frontends; self-heals a
  deleted managed hook; reconciles the receiver schema in every registered
  workspace that already has a state DB while leaving absent DBs for first
  `Db::open`; removes only schema-v7 launch retry origin on downgrade to v6;
  removes that receiver schema through the older down migration; leaves
  help and version byte-idle; and restores the previous lifecycle layout
  through the down migration. The 0.86.2 cutover cases prove exact stale
  owner-only socket removal for every workspace, preservation of live and
  replacement leaves, same-version repair, and a no-op downgrade. Unit races
  replace the leaf after identity verification and saturate a live legacy
  backlog, proving the migration never unlinks the replacement and never waits
  beyond its bounded probe budget.
  `tests/install_script.rs` drives the real installer around fake versioned
  binaries to pin upgrade-after-replace and downgrade-before-replace ordering.
  Its `rust_version` cases use a fake `rustc` to pin the old-compiler stop:
  nothing built, migrated or replaced, and uncertain versions left to cargo.
  `tests/stop_hook_actor.rs` proves the stable response ID and actor/channel
  completion contract for a Codex-style `thread_id` payload. It also pauses a
  real session-stop bridge after payload parsing, rotates the same live Claude lineage
  through the real session-start bridge, and proves the stale completion is
  rejected after serialization. A deterministic publication-failure fixture
  proves every registered frontend retains `active` state and leaves no staged file.
- **The config store (`settings/vars.rs`).** Schema resolution against an explicit
  map (defaults vs overrides — never the real store), the `config list` table
  layout and coloring, value coercion (`4`→number), name normalization, the
  `markdown-to-pdf` prerequisite message wording, and mining an executable path
  out of shell output (a function-wrapper body, ignoring terminal noise).
- **The fuzzy picker's brains.** `HaystackBuf` slug normalization and the
  char→byte highlight map, `char_positions_to_byte_positions`, `refilter`
  (empty query keeps all; substring across stripped slugs; no-hit yields
  no matches; highlight bytes recorded), section grouping in
  `build_display_rows`, and navigation clamping (`move_*`, `page_*`,
  `selected_path`).
- **Palette state and navigation.** The generic `CommandPalette<A>` is a pure
  state machine tested for word-atom/number filtering in any order and any
  case, empty-query restoration and empty results, selection clamping, wrapping
  movement, both Ctrl navigation alias families (`Ctrl+J/K`, `Ctrl+P/N`, upper
  and lower case), Alt-modified characters as plain text, Enter confirmation,
  and Esc/Ctrl-c cancellation.
- **The parent-set invariant** (`palette/command/catalog.rs`,
  `tui/tests/palette*`). The catalog returns the *same* commands with a task
  highlighted, an entry highlighted, and nothing highlighted, so the command set
  cannot drift with app state; every declared command is listed; and a
  single-member workspace loses exactly the three assignment controls and
  nothing else. Row numbering stays 1-based and gapless, and one guard asserts
  the merged catalog is long enough to need the renderer's viewport.
- **The shortcut-parity invariant** (`src/tasks/shortcuts/tests.rs`). Every row in
  `shortcuts::ALL` names the `Command`s its key runs, and the guard fails if
  `catalog_rows` does not list one. A second guard pins the exempt list —
  cursor movement, paging, scrolling, `Esc` on an error banner, and `Ctrl+P`
  itself — so widening it is a deliberate edit. A direct-shortcut architecture
  guard additionally requires each `GlobalAction` chord in the event loop to
  enter `App::execute_global_action`; `Ctrl+X` uses the same typed
  `App::close_session_target(CloseTarget)` path as the close picker across
  Main, Additional, Skill, Receiver, and waiting-skill targets.
- **Contextual versus generic wording** (`palette/command/naming.rs` through the
  palette tests). A highlighted task names every task row; nothing highlighted
  makes each read generically; a habit leaves the tasks-only rows generic; the
  notes row tracks expansion; the open-link row names what it will open. The
  same three-way split is covered for entry rows across a markdown file, a
  plain file, a directory, and no selection, including the shared
  `truncate_label_filename` / `LABEL_MAX_FILENAME` elision that keeps one long
  name from stretching the modal.
- **Target resolution and the pickers** (`palette/context.rs`,
  `palette/target.rs`, `app_brain/tests/command_targets.rs`). Unit tests pin
  which targets satisfy which command; App-level tests then run a command with
  and without a highlight and assert the two paths converge — the highlighted
  case acts immediately, the missing case raises the picker, filters by name,
  and lands on the same confirmation for the chosen row. Escaping a picker runs
  nothing, an entry command with an empty brain directory says so instead of
  opening an empty picker, and the palette's **Quit brain** and **Show keyboard
  shortcuts** rows are driven end to end through `update_application`.
- **The palette viewport and sizing** (`tui/draw_palette.rs`). `viewport_start`
  is pure: a list that fits never scrolls, a long one scrolls only far enough to
  keep the selection visible, it stops at the last page, and a zero-height list
  is inert. `palette_height` caps a long list well short of the full terminal
  while still leaving a usable run of rows, sizes a short list (the task actions
  modal) to its own content, and hands a tiny terminal everything it has.
  `scroll_position` labels a capped list and stays silent for one that fits.
  `palette_width` fits the widest row plus its shortcut hint, and a guard proves
  `FOOTER_MIN` leaves room for the hint row and its position label.
- **The help modal's width** (`tui/draw_help.rs`). `help_modal_width` is pure: a
  roomy terminal gets more than the old fixed 70 columns, a wide one keeps a
  gutter rather than filling edge to edge, and a narrow one never overflows.
- **Session rows.** Catalog and runtime tests compare stable manual/skill Show
  actions in the one palette, keep the static session commands always listed,
  allow closing any admitted session (Main, Additional, Skill, Receiver, and
  waiting skills with checked IDs) while displaying a cancellation warning on
  Receiver rows, and leave every per-session row without a direct-shortcut
  annotation. Manual-session modal tests route real key events through App to
  cover blank and duplicate input, editing, cancellation, captive accelerators,
  rendering, and trimmed fresh launches for Claude, Codex, and pi.
- **The confirmation modal** (`confirm.rs`). `handle_key` as a pure state
  machine: PDF is Yes-by-default so Enter accepts while Delete is No-by-default
  so a stray Enter cancels, toggling flips it, `y`/`n` answer directly,
  `Esc`/`Ctrl-c` cancel; plus each `ConfirmKind` carries its own accent
  (green/red), title, and question, the selected button carries the accent
  fill, and the modal shows just the file name.
- **The picker's confirm wiring** (`picker/selection.rs`). `open_confirm` /
  `open_delete_confirm` raise the PDF modal on a `.md` selection (no-op
  otherwise) and the Delete modal on any selection; confirming converts a PDF
  in place or trashes and `drop_path`s the entry (the shell stays open), and
  `reload_entries` / `drop_path` keep the query while updating the list.
- **The palette layout label** (`palette/command/naming.rs`).
  `layout_choice_label` names the opposite side, and the toggle row reads from
  the panel side the context carries.
- **Render helpers.** That `entry_line` preserves the full text, coalesces
  a highlighted run into one correctly-colored span, and paints the
  selection background; that headers/empty-states carry the right text.
- **Filesystem collection** (integration). `entry::collect` against real
  temp trees: bucket tagging, `~/brain/...` rewriting, hidden-file
  skipping, root-skipping, tolerance of a missing bucket, plus
  `collect_with(Hidden::Include)` walking into a dotted directory and marking
  everything below it hidden.
- **The session store** (`state/`, in-memory SQLite). Scoped resume
  ordering, exact composite-scope `claim` win/lose, registration + `release`
  round-trip, `completed` to `active` reactivation for every frontend, exact
  composite-scope `reap_dead_locks` with an injected pid-liveness predicate,
  preservation of equal opaque IDs across scopes, the
  two-shells-take-distinct-sessions invariant, and `panel_side` round-trip +
  flip. `open_in_memory` / `with_pid_alive` are the test seams
  (deterministic clock + injectable pid probe), so no real process or wall
  clock is involved.
- **Launch builders** (`session.rs`). `AgentKind`, `Plan::decide` (resume vs
  fresh), `build_llm_command` (Claude `--resume`/`--session-id`, Codex `resume`
  and no Claude flags for fresh launches, shell-quoting, and typed rejection of
  blank compatibility-plan session IDs), and `env_for`. The command matrix
  lives here once; the integration characterization suite keeps only its real
  hook and environment boundaries.
- **Agent compatibility and acceptance boundaries.** Registry and controller
  tests run executable Claude fixtures below, at, and above the 2.1.345
  minimum, plus malformed output, identity-free numeric output,
  noisy or ambiguous wrapper output, and an unavailable command. They prove
  only one exact official Claude Code version record is accepted, doctor
  requires a compatible Claude and Codex (`codex-cli 0.178.0` or later), the
  controller rejects incompatible Claude or Codex builds before transport work,
  and configured commands stay redacted. Shared bounded-runner
  characterization still covers timeout, output, wrapper, and process-group
  behavior. Installer and doctor tests cover idempotence, rollback, and exact
  stale extension/bridge detection. The standalone-installer suite also starts
  from stale mixed Codex hooks, runs repair twice, and proves canonical generic
  hooks are installed exactly once while unrelated settings survive.
- **The user's own Claude setup.** `src/agent/claude/user_setup/tests.rs` covers
  each item: linked and missing files, a path with spaces, folders Claude writes
  to, and unreadable plugin lists. `tests/m1_release_launch_wiring/` launches
  both access modes and checks what each one can see. Live runs give every
  Claude user a linked rules file and a linked skill, and `P16:claude` requires
  both in every request that reaches the model.
- **Portable advisory access policy.** `tests/workspace_access_policy.rs`
  proves first/later create and attach defaults, valid-v2 upgrade seeding,
  strict typed status, trusted config mutation, and default-switch byte
  preservation. Access-store unit tests prove malformed-byte preservation and
  live-file continuity, temporary cleanup, and successful retry across an
  injected pre-replace interruption.
  `tests/access_boundary.rs` pins the exact non-sandbox prompt fragments,
  unrestricted absence, immutable inbound separation, all actor/session/triage
  contexts, honest themed status, and the deliberately bypassable literal-path
  warning. `tests/agent_access_adapter.rs` proves Claude system-prompt, Codex
  developer-instruction, and pi appended-policy installation, selected cwd, the explicit minimal
  environment, and real shell argv termination for option-looking prompts.
  App-level controller tests capture the actual fresh/resumed main-panel,
  authenticated SMS/email, and triage launch specs for all frontends, including
  exact trusted policy, cwd, separate prompt, actor, and channel. A nested-process PTY test proves unrelated inherited workspace
  secrets do not reach the child after `env_clear`; a temporary-HOME profile
  regression proves the non-profile shell cannot recreate a filtered secret.
  Adapter environment unit tests prove each frontend receives only its own
  configuration variables from the ambient environment.
- **Workspace capabilities.** `tests/workspace_capabilities.rs` separates
  portable logical selection from selected-record machine material, pins the
  missing-versus-empty skill defaults, normalized/invalid logical names,
  malformed transport data, unavailable credentials, and skill sources. It
  verifies Claude's owner-only strict MCP JSON and conservative direct-command
  evidence, Codex's secret-free documented per-call overrides against the
  installed parser, pi's exact skill selection and unavailable MCPs, collision-free stdio secret remapping, honest enforcement
  reports, exact symlink-free actor/root-local skill rendering without
  global-registry mutation, canonical machine-source containment, parent-link
  retarget rejection, lifecycle cleanup, safe symlink unlinking, cache-root and
  actor-ancestor sentinel preservation, and redacted status/Debug output.
  Setup-seam tests prove unrestricted startup does not parse unused malformed
  capability lists for every frontend while mode/live fields and all
  workspace-only capability fields stay strict. App-level tests prove
  unrestricted launch assembly does not parse unused malformed capability data
  and both workspace-only main and triage requests attach the same plan.
  Controller unit tests exercise the complete access-mode/capability-plan
  matrix and prove only unrestricted-without-plan and matching
  workspace-only-with-plan reach frontend or transport work. App launch tests
  also prove malformed capability configuration leaves a free resumable
  session unclaimed and clears the attempted response identity.
- **Facade source boundary.** `tests/agent_registry_boundary.rs` rejects public
  concrete frontend modules, adapter traits, or adapter operation exports and
  guards shared call sites against direct frontend branching. Its receiver
  lifecycle guard rejects terminal snapshots, typed text, submit/new-session
  input, and fixed sleep from receiver coordinator modules while leaving those
  generic interactive operations available to human panel callers. Its typed
  `AgentController` classifier uses an explicit receiver-safe lifecycle
  allowlist, so a newly introduced method fails closed until classified. A
  mutation fixture proves that unknown-method rejection. Black-box
  integration tests launch all three frontends through `AgentController` and a
  recording transport. The adapter contract table also drives identical
  normalized observation requests through Claude, Codex, and pi, proving
  ordered missed-boundary recovery, pulse-only newer revisions, and explicit
  current/prior/placeholder session rotation behavior. Focused parser tests
  cover the exact eleven fields,
  duplicate/missing/unknown fields, identifier and revision bounds,
  phase/timestamp consistency, equal and regressed cursors, identity/session
  mismatches, missing files, exact 4096-byte acceptance, one-byte-over-limit
  rejection, exact 256-byte identifiers, permissions, non-regular files,
  nonblocking FIFO rejection, symlinked cache ancestors, metadata-to-open
  replacement, stable-length short reads, trailing JSON, and redacted
  diagnostics. Cross-poll tests pin timestamp immutability, phase preservation,
  lifecycle order, and a nondecreasing emitted stream while allowing a newer
  progress pulse with no new phase. Producer tests also cover exact
  accepted-turn correlation for every frontend's own payload shape (Claude's
  `prompt_id`, Codex's `thread_id`, and the `turn_id` pi reports), and
  revocation by a later non-marker root prompt. They
  force accepted-to-progressing and progressing-to-completed wall-clock
  rollback, proving each new snapshot clamps to durable producer time and
  validates before publication. Lock-leaf, parent-directory, post-replace, and
  cleanup replacement races prove every producer mutation stays confined to
  owner-only descriptor-opened cache and observation directories. A
  deterministic post-read seam rotates session ownership on another thread and
  proves the controller's fresh post-delegation check returns no facts. A
  second seam removes the exact live `brain_sessions` tuple after controller
  validation and proves the state transaction still refuses a nonterminal
  observation. A structural
  receiver scan covers both coordination trees, the services conversion path,
  plus background receiver-tab
  ownership and rejects provider enum branches and literals, concrete adapter
  or parser ownership, transcript/rollout/event grammar, raw revision access,
  direct normalized-reader
  access, and observation-path access outside launch/controller ownership.
  Composed App tests then drive that neutral facade through Claude, Codex, and
  pi. They prove an unobserved launch remains `launched`, current-session
  rotation persists exact acceptance, a newer full snapshot atomically catches
  up accepted plus progressing, and a cursor rebuilt from durable accepted
  evidence sends exactly progressing then completed across the App-to-store
  boundary without re-emitting accepted. An exhaustive generic-observation type
  test permits only accepted and progressing, while the terminal continuity
  matrix proves the registration-aware path remains authorized. Terminal tests
  atomically combine the normalized boundary set, revision and session cursor,
  exact completed-session binding, stored and incoming timeline validation,
  portable transcript append, immutable final-answer outbox insert,
  answer-ready transition, and agent-claim release. They prove exact duplicates
  append once after later transcript turns and binding changes, crossed
  registered sessions fail closed, conflicts fail closed, statement failure
  rolls back, artifact
  body precedence retains lifecycle evidence, lifecycle-only completion stays
  nonterminal, and a future-skewed stored boundary remains monotonic. The
  descriptor-bound artifact matrix covers symlinked ancestors and leaves,
  FIFOs, permissive files, short reads, growth, inode replacement, malformed or
  unknown JSON, blank and oversized answers, same-length in-place rewrites, and
  every identity mismatch. The reconciliation matrix separately proves that
  notice, control, and fallback-only rows cannot protect incomplete
  `answer-ready` or `delivering` jobs as final-answer proof. Recovery claim
  coverage keeps an older exact final-answer row active while
  proving a later due recovery is still discovered with its original token and
  owner. App boundary tests
  cover crashes before and after commit, the two-App window between answer
  commit and originating controller shutdown, exact origin acknowledgement,
  end-to-end dead-owner takeover after atomic lock-reap acknowledgement,
  a deterministic two-connection replacement-owner race between liveness
  sampling and the immediate reap transaction,
  same-PID main-session and stale-PID takeover denial, multiple same-instance
  cleanup rows with a later answer commit, fair bounded retries for multiple
  still-live cleanup controllers, full-registry preservation of the next exact
  controller and artifact, durable selection that rotates one persistently
  failing oldest fresh-App cleanup behind a later row, durable session-release
  and artifact-cleanup retries, sync-start
  failures, durable answers, and next-job release. They prove that controller
  shutdown opens the cleanup fence, session and artifact flags progress
  independently, and task reload plus sync wait for both. Agent-controller
  contract tests cover kill failure, a child still running after the bound, and
  confirmed exit without timing sleeps; only confirmed exit opens the durable
  fence. A fresh App resumes
  only an eligible cleanup without reclaiming agent work. Schema tests cover
  same-version cleanup-table, legacy instance-unique-index and shutdown-ack
  column repair, progressed and untouched pre-fence rows, content and credential
  exclusion, and v12 downgrade cleanup. Down tests prove repaired progressed
  cleanup completion, repaired untouched refusal, exact session and private-artifact
  discharge, and filesystem failure with intact authority plus idempotent
  retry. That matrix
  also proves fresh and
  rotated native sessions become the next message's exact resume target for all
  three frontends, including Codex placeholder rotation, while a
  forced binding write failure leaves completion retryable. Deterministic cases
  cover missing, malformed,
  unrelated, equal-revision, and completion-only evidence; owner loss between
  read and transaction; artifact plus lifecycle completion in one tick; a
  paused stop-hook observation publication that cannot expose completion or an
  artifact early; exact artifact answer persistence without provider IO versus
  no lifecycle-only completion; exact-instance
  response, snapshot, and lock cleanup for all five exit routes; stable
  content-free diagnostics; and FIFO release to the next durable job.
  The final BR-15 parity matrix ticks the App separately after reordered
  progress, exact submit, later progress, and terminal evidence for every
  frontend. Claude and Codex finish through `agent_session_stop_hook.py`;
  pi finishes through its real `agent_settled` to stop-hook path. Normal,
  duplicate, repeated-progress, and completion-first cases preserve every first
  boundary while advancing only the latest progress evidence. The pi
  harness also proves a later unrelated user turn revokes pulse eligibility.
  Replacement tests then send later progress after symlink, permissive,
  malformed, truncated, wrong-token, and ambiguous same-scope entries, proving
  the producer preserves each entry and the App retains the durable row and tab
  while emitting only its stable category. A fresh-App restart test proves
  `launched`, `accepted`, and `processing` rows are neither reclaimed nor
  replayed. Exact `i64::MAX` characterization crosses the strict snapshot,
  reader, controller, App, SQLite, reconstructed cursor, saturated producer,
  and a subsequent no-newer poll without wrap or timestamp loss. Composed
  saturation regressions start from accepted and progressing snapshots, run the
  real required-write stop path for Claude and Codex plus pi's real
  `agent_settled`, and prove the unchanged maximum snapshot can still yield one
  artifact-only TUI completion, exact cleanup, and no repeated delivery. The
  focused bridge contract also proves mismatched, nonterminal, malformed, and
  injected failed-write inputs remain rejected. The privacy
  guard discovers relevant Rust, Python, JavaScript, TypeScript, completion, controller,
  store, migration, and fixture surfaces by both semantic markers and
  observation/receiver-completion path names, so a future module joins the audit
  before it copies an existing symbol. Across every discovered surface, its
  quoted-literal policy rejects non-generic macOS, Unix, and Windows home paths,
  non-reserved email domains, and URL or IP literals outside localhost,
  loopback, documentation, and reserved example, test, or invalid namespaces.
  Valid percent-encoded IPv6 zone identifiers are classified with their address
  before legitimate placeholder syntax is considered.
  Path-discovered observation and receiver-completion producers additionally
  reject a standalone non-reserved bare hostname with or without its final DNS
  root dot, a hostname with port even when its valid TLD resembles a repository
  filename extension, and a bare private IPv6 address based only on the literal,
  independent of variable names or surrounding context words. Mutation tests
  use a neutral binding to prove each private category fails while ordinary
  repository filenames, generic fixtures, and dotted lifecycle identifiers pass.
  Runtime prompt, body, response, sender,
  recipient, credential, local-path, and private-host canaries cross submit,
  tool, direct stop-hook completion, pi `agent_settled`, Debug, error, and
  diagnostic paths. Snapshots, logs, diagnostics, and process output contain
  none of them; token values stay redacted from Debug and diagnostics, while
  trusted artifacts retain only their intentional opaque identity fields and
  private completion body. Separate full-model canaries format the nested
  inbound job, attachment, conversation identity and transcript, native binding
  and session plan, durable job and claim graph, recovery effect, unavailable
  notice, observation, and completion request. Adjacent canaries also format the
  agent session, session scope, Fresh and Resume plans, launch request,
  observation result, and reply envelope reached by receiver execution. A
  structural guard forbids those content-bearing types from regaining automatic
  `Debug`, including multiline derives and manual implementations that delegate
  to nested fields. The diagnostic guard scans every privacy-test module and the
  adjacent launch-redaction test; mutation coverage rejects raw whole-value
  assertions, captured process output, and private-value interpolation. Absence
  checks therefore run before fixed-shape predicates, and harness failures report
  only stable labels, status categories, byte lengths, and case indexes.
  A real `agent_session_stop_hook.py` producer creates
  both the exact artifact and a valid completed observation beyond the renewed
  local lease, then crosses the controller and App transaction. That test proves
  the producer time is persisted as evidence while a separately sampled
  post-validation App time authorizes one commit and cleanup; a regression
  mutation that reuses evidence as authority leaves the job launched. The
  separate validation-expiry test remains fail-closed.
  Existing exit and shutdown cases prove that no terminal evidence means local
  cleanup without replay or durable regression. No fixed sleep is used.
- **The new-tab opener** (`open_target.rs`). `edit_shell_command` (cd +
  editor, quoting) and `iterm_new_tab_applescript` (embeds the command,
  escapes `"`/`\`).
- **The brain shell's pure bits** (`tui/`). `startup_focus` (the shell
  lands in the tasks view at startup), `focus_tasks`/`focus_brain`
  (logical `Alt+H` main-view / `Alt+L` brain-panel focus on either saved panel
  side), `panel_borders` (the right panel owns the
  divider), and `key_to_bytes` (non-semantic key → terminal byte encoding).
  Recording frontend/transport tests under `tui/app_brain/tests/` cover
  `AgentController` and its App consumers: failed fresh registration prevents
  launch, Enter calls semantic submit and reactivates the scoped store row,
  injected work uses the selected adapter's semantic busy-turn sequence,
  `Ctrl-N` targets the effective Manual or Skill tab, shutdown fires once, and
  closing or exiting Main hides the panel when no other tabs remain while
  reserving Main's native binding until TUI quit. It also proves half-page scroll targets the
  visible skill-session controller and whole-shell teardown explicitly shuts down
  every controller. The actual `App::open_skill_session` path uses
  the selected adapter, includes only ephemeral hook metadata, and creates no
  session row. Prelaunch validation tests prove capability and response
  identity errors happen before a resumable claim and clear the attempted
  response identity. Manual teardown releases the frontend-rotated native
  binding by its exact persisted manual ID and interactive scope.
- **Persistent Manual sessions.** `manual_session::tests` covers trimmed,
  nonblank, ASCII case-insensitive unique names and role invariants.
  `state::manual_session::tests` uses real SQLite transactions to cover scoped
  ordering, uniqueness, exact registration/attachment/replacement, close
  compaction, Main protection, foreign-key rollback, lock release without
  mapping deletion, and schema up/down preservation of native history.
  `tui::app_brain::tests::manual_session` composes real App and state-store code
  with recording transports and an injected clock for all three frontends:
  fresh launch, exact saved restore, first Main adoption, refusal replacement,
  early-exit guards, closable/reopenable Main with reservation, Additional close,
  shutdown persistence, workspace-based default naming, durable rename without
  native-session mutation, renameability gates, and shared palette identities.
  Checked-handle close-picker paths prove stale targets never fall through to
  another session or shut down an unrelated controller. `manual_session::failure_feedback` drives the real search
  palette, rename picker, App, and renderer through spawn, SQLite persistence,
  close, and early-startup failures. It proves visible feedback survives the
  next key, view navigation, and an active rename picker, and that Esc
  acknowledges only the current input owner. These tests use real temporary SQLite databases;
  the external agent transport and startup clock are injected test boundaries.
  `hook_integration` runs the real lifecycle bridge against isolated databases
  to prove exact manual mapping rotation for Claude, Codex, and pi,
  rejection/rollback isolation, and compatibility without the mapping table.
  `startup_migration::manual_session` runs the real binary's installer migration
  route to prove idempotent v14 downgrade preserves native history and leaves
  receiver v13 intact for the existing downgrade chain. It also proves upgrade
  and current-version reconciliation restore missing managed tables/indexes
  without creating a database for an unused workspace or rewriting a healthy
  database. The existing tasks-doctor snapshot regression remains byte-exact.
- **Focused TUI state owners** (`tui/state/`). `AppContext` tests pin immutable
  workspace, path, config, and frontend identity, including whole-snapshot
  config replacement. `BrainPanelState` tests pin main-controller and
  skill-session ownership, controller-derived completion actor identity,
  actor/turn transitions, controller shutdown, monotonic tab identity, and
  checked exhaustion with unchanged state. A focused App launch-boundary test
  forces the exhausted state through a test-only owner fixture, drives the real
  `open_skill_session` transaction, and proves the rejected controller and
  completion signal are cleaned up while the selected tab and tab collection
  stay unchanged and the error is reported.
  The same owner tests now interleave skill and receiver tabs to prove one
  never-reused ID stream, stable rendered/navigation order, failure-safe
  allocation cleanup, distinct receiver metadata and controller lookup, and
  whole-shell receiver shutdown. Composed App tests hold the main view, panel
  visibility, effective tab, and focus fixed across background receiver insert,
  exit observation, removal, and rejected allocation; they also prove receiver
  teardown is independent from main and skill controllers. A renderer test
  prevents receiver tabs from advertising the skill-only close shortcut.
  `AppServices` tests use focused runner, sync, and receiver-attachment
  coordinator seams to pin semantic effects, and `StatusState` tests separate
  transient and persistent messages while covering triage-gate, live-toggle,
  and sync-poll transitions. Standalone
  `TasksState` tests
  cover construction, view source changes, assignment and query filtering,
  logical-day rematerialization, selection, notes expansion, body rebuilding,
  wrapped-row layout, and scroll
  clamping. Standalone `ShellState` tests cover construction, main-view and
  focus transitions, panel side and hit-test layout, embedded search, logs, and
  active-tab selection against the set of open session identities. Call-site
  tests use semantic transitions, owner-side policy decisions, typed effect
  plans, or the iterator-backed task panel model, never aggregate field
  representation.
  `tests/tui_state_aggregates_architecture.rs` extracts every focused owner
  struct body, pins the exact private owner-field types, and requires App to be
  exactly the eight-field composition of context, tasks, brain, shell, overlay,
  services, status, and receiver. It requires one private declaration for every
  owned field and rejects duplicates or former flat declarations across
  visibility forms. Its positive API allowlist, exact tokenized projection
  shapes, and focused consumer signatures pin the permitted aggregate surface. A tokenized
  dataflow scan rejects direct or aliased representation access, propagates
  aggregate taint through intermediate lets, resolves local raw/reference
  return aliases, and rejects raw `App` forwarding through multiline typed or
  parenthesized bodies. A separate structural scan rejects immutable App
  methods whose entire body merely forwards a context or brain query to one
  owner. It derives taint only from the returned expression and its transitively
  referenced transparent local bindings, resolves shadowed names from the
  latest lexical binding, and ignores dead bindings. Explicit cross-owner
  mediation remains allowed. Synthetic renamed forwarders, typed and
  parenthesized alias chains, shadowing, dead bindings, and cross-owner fixtures
  pressure-test each guard branch.
- **Skill sessions** (`skill_session/`, `tui/app_skill_session/`,
  `tui/app_brain/tests/skill_session.rs`). The pure half is unit-tested directly:
  what the workspace offers (`available`: the builtin daily triage only while the
  check is enabled, then the parsed `skill_sessions` entries), what a running
  session withdraws (`runnable`), how a malformed definition degrades without
  renumbering its siblings' keys, ShellState-owned tab-strip / `Alt+<digit>`
  slot resolution, the interactive editor's
  routing and list arithmetic, and the signal's parse + close gate (including
  rejecting a token that isn't safe as a file name, since it arrives in a request
  body). Recording-transport App tests then prove the wiring: a configured session
  launches its own prompt (plus the appended completion protocol) under its own
  tab title, two sessions run as separate tabs and complete independently (only
  the tab whose token arrives closes, and its start row returns), a declared
  required output holds a tab open until it exists, and neither a stale signal from
  a dead shell nor a signal for another tab closes a freshly-opened one.
- **Durable receiver state.** Focused tests under `state/receiver/tests/`
  exercise stable SMS and verified/fresh email identity, frontend-specific
  native resume versus transcript fallback, durable acceptance and reopen,
  provider deduplication scope, FIFO selection, owner-checked transitions and
  renewals, every persisted lifecycle state, retry overflow, millisecond
  timestamps, foreign keys, transcript/binding replacement, and schema
  reconciliation. Recovery tests prove an expired queued or due planning retry
  remains claimable, while every `launching` or later state is fenced from
  automatic replay after a successful process may exist. Successful-spawn App
  tests inject owner loss, allocation failure, and launch-commit failure to
  prove each ambiguity stays nonclaimable. Schema tests reconcile valid token
  text by parsed UUID identity, canonicalize case variants, regenerate invalid
  or colliding values with the bounded allocator, and prove fresh, partial,
  damaged, exhausted, and idempotent rows. Recovery-policy tables cover every
  state, equality expiry, separate launch and accepted-recovery budgets,
  authorization-time deadlines, future-skewed evidence, and saturating
  arithmetic. Store reconciliation tests cover wait at the millisecond below a
  boundary; live and expired-owner preacceptance timeout; first accepted stall;
  exact native binding; ownerless recovery persistence, reopen discovery, and
  terminalization at minus one/equality/after each recovery and absolute
  deadline; second-stall and absolute-expiry terminalization that preserves and
  redrives the exact tuple after reopen; wrong-ack rejection; exact failed-state
  acknowledgement that releases registration and session lock; recovery
  exhaustion. App tests begin with the real fresh placeholder registration,
  rotate its lifecycle row to a distinct native session without prebinding the
  fixture, and prove accepted-stall plus absolute-expiry cleanup cannot release
  the native lock before acknowledgement and can release it afterward. A
  prior-binding Fresh-conflict group constructs the full production lineage
  from prior native session through launch placeholder to observed native
  session. It covers accepted stall, absolute expiry, null and prior-valued
  registration actual IDs, process restart, exact acknowledgement, changed
  actual/job/token/instance/session rejection, unrelated instance preservation,
  prior-session preservation, and FIFO advancement. A composed App case repeats
  the conflict, restart, cleanup, and later-job flow. The missing-attribution
  case proves terminalization does not persist an unacknowledgeable tuple. A
  separate restart case proves a dead non-rotating fresh registration remains
  cleanable while its pre-acceptance conversation is still unbound, preserving
  Claude parity. Store coverage includes legacy completion ambiguity; single
  pending notice intent; FIFO
  release only after terminal cleanup; ordinary launch CAS rejection for a
  claimed recovery; and unsafe resume terminalization. Two store
  handles prove only one full-snapshot CAS mutates the row while the later
  reconciler returns the same read-only cleanup redrive. A deterministic
  separate-handle immediate-lock interleaving proves a second reconciler cannot
  read and write through the first transaction. Exact completion winning first
  defeats reconciliation, while reconciliation winning first fences late
  progress, completion, renewal, and process-exit writes. Recovery claim tests
  prove claiming only an already-due attempt preserves identity and first facts,
  consumes no additional budget, establishes the launch deadline, honors the
  exact cleanup-acknowledgement fence, and refuses both targeted and discovered
  recovery behind an older expired-owner lifecycle or due ordinary retry, but
  not behind an older active job with exact final-answer delivery proof.
  Cross-tests prove the ordinary retry seam rejects recovery attempts and the
  exact recovery planning, registration, spawn, and shutdown failures
  terminalize with notice intent. Completion remains atomic across the
  lifetime/current-attempt evidence split. The v9-to-v10 matrix makes renewed
  claims and future-skewed launches immediately due while deriving only safe
  finite accepted-work deadlines; partial-v10 repair restores immediately
  reconcilable deadlines. Adjacent 0.84.8 startup tests damage each cleanup
  identifier separately, then prove exact registration/session reconstruction,
  notice intent, cleanup redrive after reopen, wrong-ack rejection, exact-ack
  registration and lock release, and cessation of redrive. Ambiguous and
  effective-session evidence plus unique frontend, actor, and channel mismatches
  for both missing halves fail closed without releasing unproved resources.
  Store tests also prove complete-tuple acknowledgement repeats those three
  conversation-attribution checks before releasing a registration or lock,
  while v10
  down removes both cleanup columns and terminalizes recovery work
  before the v9 downgrade matrix crosses every lifecycle state, down, and the
  old v8 claim query, proving all
  post-spawn ambiguity becomes conservatively failed. The state test wrapper
  and store are split along identity, acceptance, claim, conversation,
  completion, and schema seams rather than collected in one oversized file.
  Schema-v11 tests prove partial notice-lease repair and exact v11-to-v10 removal.
  Deterministic separate-handle mutations prove the v11-to-v10, cleanup-fence,
  and v10-to-v9 downgrade boundaries reserve the immediate writer before reading
  mutable column or version authority, then evaluate the post-lock shape. Separate-handle
  notice tests prove one finite claimant, wrong-owner acknowledgement refusal,
  retry after exact lease expiry, and ordinary FIFO eligibility while notice
  handoff remains leased. Exact stale-registration tests require the complete
  cleanup tuple and a dead recorded PID; a matching live process fails closed.
- **Receiver dispatch state.** Composed `tui::app_brain::tests` drive the one
  production durable tick with an injected clock and event barriers. They prove
  that a busy main panel is untouched; equal timestamps use job-ID FIFO order;
  later arrivals stay durable and unclaimed during an active run, then launch on
  the next tick; Claude, Codex, and pi each receive a new isolated
  controller and PTY; and launch, close, and the next launch preserve view, tab,
  visibility, and focus. Exact-completion tests cover crossed artifacts, claim
  renewal, expiry and replacement after terminal validation, ownership loss,
  the exact live-session transaction guard, merged artifact and lifecycle
  evidence, future-skewed durable boundaries, progressed stale-state refusal,
  child exit, spawn failure, successful-spawn ambiguity, orderly active and
  claimed shutdown, reply delivery, task reload, and sync push. Attachment tests
  prove shared Resend/download cancellation authority, cancellation during
  process publication, process-group kill and reap, `.part` rename, unread-result
  directory cleanup, and idempotent worker shutdown without fixed sleeps.
  Deterministic teardown observers advance the injected clock during worker
  shutdown and only after an owned directory Drop, proving each retry timestamp
  is sampled after all cleanup. A
  focused tab test proves
  that a second simultaneous receiver controller is rejected and shut down
  without changing the user's selected tab, view, visibility, or focus.
  BR-16 recovery tests additionally pin reconcile-before-restart ordering,
  shutdown and exact artifact cleanup before durable acknowledgement, recovery
  priority over later FIFO work, persisted-frontend command selection, exact
  native resume under a fresh instance, resume-only prompt privacy, typed
  recovery process exit, completion through the ordinary exact response path,
  terminal-notice migration to the generic durable outbox before FIFO advancement, and reconstruction
  after an exact stale PID, recovery-only retry after a post-registration store
  error, independent notice and cleanup acknowledgement, retained local cleanup
  authority across shutdown/artifact/store failures, and disabled no-spawn with
  deterministic re-enable continuation. Focused authority matrices cover store
  failure after all six slow pre-spawn boundaries, retryable pre-spawn cleanup,
  post-spawn owner loss or store failure, commit false, commit errors before and
  after a visible write, both tab-allocation failures, final-owner loss or store
  failure, and shutdown failure at every cleanup cut. They assert one spawn,
  exact controller and session fencing, no private prompt replay, and later
  exact cleanup or activation. The spawned-cleanup matrix keeps shutdown failing
  through launch-deadline equality, attempts a competing native-session claim,
  checks pre-spawn effect attachment, and covers visible-write restart redrive,
  claim-expiry cleanup, orderly shutdown proof, exact wrong-identity rejection,
  live/dead PID restart decisions, and a real two-handle reconciliation race.
  A separate active-owner-loss matrix places a second SQLite handle exactly
  between App reconciliation and both claim renewal and observation CAS. It
  proves deadline-minus-one waiting, equality terminalization, repeated
  shutdown failure, wrong-effect rejection, live-PID refusal, exact dead-PID
  restart completion, unrelated-registration preservation, sole exact
  acknowledgement, and immediate FIFO continuation.
  An `AgentKind::ALL` end-to-end matrix stalls ordinary accepted work, resumes
  exact native history in a fresh remote instance through each configured
  command, observes accepted, progressing, and completed evidence through
  `AgentController`, and completes recorded response delivery without replaying
  inbound content.
  Registration mismatches cover job token, actor, channel, frontend, native
  session, source, lock PID, and registration actual session, while unrelated
  registrations remain unchanged. All use injected clocks and recording
  transports; none use wall-clock sleeps.
  `tests/tui_receiver_runtime_architecture.rs` rejects
  the former receiver field bag on `App`, direct representation access outside
  `tui/receiver/`, and cross-feature refresher/sync adapters or IO inside the
  runtime. It also pins the intent refresher and nonblocking attachment
  coordinator behind semantic `AppServices` operations; its runtime scan
  includes the receiver facade as well as `runtime.rs` and its children.
  `sync/freshness.rs` tests the strict two-hour message threshold;
  `sync/journal.rs` proves push-only/aborted rows do not refresh it.
  `server/delivery.rs` verifies that provider delivery is dispatched off the
  TUI thread. `server/reply/` proves that an SMS body loses every markdown
  marker before its length is measured, that near-markup (`2 * 3`,
  `snake_case_name`, an unpaired `**`, a non-address `<…>`) survives verbatim,
  and that code content is delivered as written; the `plain_text/block.rs` and
  `plain_text/inline.rs` suites cover their own edge cases (fence verbatimness,
  a `#` with no space, a dash rule versus a dash bullet, unpaired spans). The app receiver tests mutate `users.json` and the machine
  registry after queue acceptance, then prove Claude, Codex, and pi launch
  through `AgentController` with the captured actor, channel, response email,
  and allowed participant recipients.
- **Receiver admission and workspace isolation.**
  `tests/receiver_workspace_isolation.rs` uses focused fixture and model
  support modules with deadline-bounded polling and no fixed sleeps. It drives
  both real-process fixture types through one shared permit so full-suite load
  cannot stampede optimized server startup. A test that replaces a fixture
  first drops its orderly-shutdown predecessor. Each directly spawned child is
  owned by an unwind-safe guard that kills and reaps it if startup polling or
  later fixture construction fails. The suite drives
  signed SMS through the real shared process into the exact UUID-scoped
  durable queue and proves HTTP success cannot precede the committed row. A
  second real-process fixture registers two live workspaces with distinct
  numbers, credentials, and actors for the same normalized sender, posts every
  request to the one machine-wide `/sms` URL, rejects a request signed with a
  peer workspace's credential (in both directions: a peer's number and a peer's
  token), then proves each request enters only its exact workspace DB.
  The suite also rejects an unknown sender and cross-workspace frames, verifies
  the 1 MiB body cap, and proves disabled or missing targets return one
  channel-specific unavailable response while another workspace keeps the
  process alive. Composed HTTP cases drop the client response after a complete
  write, observe the committed row, retry the same provider ID, and require one
  original job/conversation. A second case kills the shared child abruptly,
  observes production heartbeat/election recovery and re-registration, then
  proves the retry still resolves to that row. A 64-row durable queued-capacity
  case maps the rejected sixty-fifth SMS to the existing unavailable response
  without inserting a job or conversation. Absent-process coverage proves no
  responder is invented, while durable admission tests prove response loss,
  provider retry, process crash, and restart retain one exact database row. A
  signed Resend event submitted while its exact TUI is unavailable is replayed
  after re-registration; the replay must remain outside the durable store and
  must not reach the Receiving API.
  Pure tests under `server/receiver/dispatch/tests/` pin the synchronized late
  revocation boundary separately from provider-ID coordination: in-flight
  duplicates are unavailable, every later successful SMS/Email retry re-enters
  durable acceptance, and only verified-unavailable Email is retained in the
  bounded workspace/channel discard set. A barrier test verifies that an
  unavailable duplicate defers its discard, returns retry instead of success,
  preserves the in-flight reservation, and becomes remembered when the pending
  acceptance resolves. Store tests prove durable provider
  deduplication returns the original row before queued-capacity rejection.
  Barrier-driven dispatch tests disable
  exact live authority after actor resolution and prove revalidation prevents
  any durable admission. Typed provider tests preserve ignored-event 202 and
  upstream 502 outcomes. Injected Resend fetch tests cap both provider
  responses, and a counting reader proves only one proof byte beyond the limit
  is consumed. Inbound email identity is pinned at the boundary that produces
  `AuthenticatedInbound`: a realistic `Display Name <addr>` `From` header
  authenticates, thread participants reduce to bare addresses so the reply
  allowlist can match them, and an unparseable participant is dropped rather
  than carried forward. `users::normalize_mailbox` is tested directly for
  display names, quoted display names containing a comma, non-ASCII display
  names (which must not be split mid-character), and values with no usable
  address; a companion test pins that `normalize_email` still refuses to guess,
  so configuration validation is unchanged. `delivery::allowed_thread_recipients`
  proves a display-name `resend_from_email` is still excluded from its own
  reply. `server/receiver/http/email/body/tests.rs` covers prompt shaping as
  pure functions: HTML becomes readable text with `script`/`style` bodies
  dropped, `<br>` and entities preserved, an in-budget message passed through
  untouched, and an oversized one truncated on a character boundary with a
  notice the agent can see.
- **Workspace-specific receiver setup.**
  `tests/receiver_setup_workspace.rs` runs provider-free, local CLI fixtures
  against two selected workspaces. It proves distinct Twilio and Resend secrets
  remain in their exact machine records, numeric-looking secrets remain strings,
  output contains the machine-wide `/sms` and `/email` URLs (and no ingress)
  without secret values, and setup writes portable user mappings without rotating either
  manifest. It also proves channel-specific address requirements and ingress
  stability across rename, alias, default, and a second-machine attach. The
  command-owner test records that setup and set both notify only the selected
  UUID through the existing-process reload seam. Security regressions spawn the
  real binary with separate and assignment-style secret/address arguments,
  then inspect both the mode-`0600` run log and `--verbose` output. Validation
  cases cover supplied and existing selected-record values, malformed public
  origins, both provider sender forms, guided clearing, conditional channels,
  and redacted failures. Injected failures after the provider write, users
  write, and every registry-declared lifecycle directory, hook-settings lock,
  and artifact write compare an exact recursive before/after tree. The snapshot
  includes bytes, modes, symlinks, directories, and pre-existing lock files,
  proving exact restoration, peer preservation, rollback-error aggregation,
  and no live reload after failure. Static-artifact regressions separately
  prove leaf and parent symlinks cannot escape the selected workspace, an
  external dangling chain creates no target, and an in-workspace symlink
  remains intact across idempotent installation. The standalone installer also
  rejects a symlinked plugin parent whose referent is outside the selected root.
- **Shared-server lease state.** `server/lifecycle/table.rs` uses injected
  monotonic instants and timing values to prove that different workspace leases
  coexist, duplicate live workspace, ingress, or lease identities fail, an
  already-expired incoming lease is rejected, heartbeats renew only their
  matching lease, expiry cannot expose stale routing data, and final orderly or
  expired removal requests shutdown. Late heartbeat/update errors and a
  rejected registration also preserve a latched final-expiry shutdown for the
  next watchdog tick. It drives every `LeaseTable::apply` action branch
  directly. The suite also proves
  that a previously registered ingress stays distinguishable as `NoLiveTui`
  after its lease is gone, rather than becoming `Unknown`. These tests have no
  process, socket, filesystem, or sleep dependency.
- **Shared-server process lifecycle.** `tests/server_lifecycle.rs` exercises
  the compiled binary under a temporary home. Pure startup tests cover live
  reuse, stale cleanup, one elected starter, and losing contenders. Process
  tests prove the hidden loop rejects a missing generation token, two distinct
  workspace leases coexist, the first orderly unregister leaves the process
  reachable, the final unregister exits and removes generation artifacts, and
  SIGTERM takes the same guarded cleanup path. A Unix-socket startup gate
  synchronizes SIGTERM immediately after state publication, and an occupied
  HTTP port proves the pre-publication cleanup owner removes an already-bound
  control socket. Barrier-driven unit races prove stale reaping and child
  adoption exclude contenders through exact identity transfer. Concurrent
  lifecycle writers also prove every complete rendered line remains intact in
  the shared append-only log. A synchronized
  pre-adoption child-loss race proves the parent retains exact cleanup until
  adoption. A barrier-held advisory mutex proves that cleanup survives brief
  contention after child loss through its explicit bounded operation, while
  the adoption race proves that cleanup cannot remove the child's transferred
  token. Controlled unreadable and malformed token artifacts prove that both
  cleanup inspections propagate errors, preserve the artifact, and allow the
  same handoff value to remove a restored exact parent token on retry. An
  elected child that never receives its first registration exits within its
  bounded bootstrap deadline. A continuously live older control process proves
  the protocol fence consumes only its bounded budget, sends snapshot requests
  only, leaves the process record and election state unchanged, and emits the
  restart diagnostic. Its companion fixture proves election resumes
  automatically after that older generation closes. Two fake TUI clients also register distinct
  workspaces, observe a deliberately killed generation, enter recovery together
  through injected heartbeat clocks and an explicit barrier, converge on one
  replacement generation, re-register, and drive final-unregister cleanup. A
  second barrier-driven race removes the final old lease after discovery but
  before startup registration and proves the bounded handshake elects and
  registers with the replacement. All external process observation uses bounded
  condition polling.
  Process-launching scenarios share a two-scenario RAII permit so concurrent
  optimized server startups remain bounded under full-suite load.
  `server/lifecycle/watchdog.rs` injects expiry and bootstrap instants directly,
  so a crashed final lease remains live immediately before TTL, requests
  shutdown exactly at TTL, and leaves an empty table without a timing sleep.
  The no-first-registration decision uses the same injected-clock boundary.
  The status test that holds an unregistered TUI beside its workspace's
  background lease makes many CLI calls, which can outlast the lease TTL on a
  slow computer. It renews each TUI lease only while that TUI is registered,
  never the background lease, and gives its gated registrations a long
  handshake deadline. That removes the expiries that made the result depend on
  the computer's speed, though an extreme stall can still time out a single
  control request. Each check also requires the original server, and each gate
  holds only once, so a lost server fails the test instead of hanging it.
- **Opaque-ingress workspace routing.** `server/router.rs` exhaustively proves
  the exact method/component grammar for provider SMS/email and
  lease-capability local habits/session endpoints, including query stripping
  and rejection of global, malformed, or
  extra-component paths. `tests/server_workspace_routing.rs` injects lease
  instants to prove only a live enabled lease resolves to its revalidated
  workspace context, while disabled, unknown, and known-without-live-TUI routes
  remain distinct. `tests/habits_workspace_routing.rs` drives the
  compiled shared process with two fake live TUIs and distinct manifests. It
  proves each ingress renders and mutates only its own habits, skill-session completion
  lands only in the selected UUID cache, unknown routes never fall back or emit
  provider acknowledgements, and disabling or removing one live lease leaves
  its peer routable. Focused sibling modules cover route isolation, body
  ordering, and CLI URL identity. Partial unknown and disabled POSTs prove the
  server responds before body completion while the control socket stays
  responsive; oversized accepted local actions prove the 16 KiB cap. A real
  `brain habits -b` call and TUI URL helpers prove a later manifest mismatch
  cannot replace the ingress accepted for the selected live registration.
  A channel-blocked context loader proves registry and manifest IO never holds
  the control mutex: snapshot, heartbeat, and unregister remain responsive,
  and the loaded ticket is rejected after unregister. Pure revision and
  blocked-route tests prove heartbeat renewal preserves a ticket, while
  disable/re-enable and identical same-ID unregister/re-register ABA
  transitions reject the pre-revocation ticket. `local_capability_tests.rs`
  proves a stopped ingress or a disabled receiver fails a loading message but
  not a loading local completion, which an identical later registration does
  fail. Maximum-revision tests and
  staged durable-admission races cover disable, unregister, and disable-enable
  ABA after final revalidation but before commit; every losing admission
  returns unavailable and creates no durable row. Failed
  enablement update or receiver-changing registration replay leaves the
  whole lease table unchanged and cannot revive or extend authority.
  A synchronized test hook on the real `SharedReceiverPipeline` revokes
  authority after production final revalidation and authorization but before
  durable admission commits. Disable, unregister, and disable-enable ABA each
  cancel the admission and create no row. Mutation coverage
  that removes authorized-state cancellation makes the real pipeline accept
  and enqueue, so the regression cannot pass through a copied test decision
  path.
  The same synchronized production race expires the exact lease through the
  watchdog/control seam after authorization and before commit. A committed
  admission held past an injected short control deadline proves unregister
  returns bounded rejection and cannot mutate authority later.
  A route lookup at exact expiry cannot consume the lease ahead of watchdog
  revocation, and an injected final-admission clock proves exact TTL rejects
  commit before the next watchdog tick. A second real-pipeline gate pauses
  after commit-side persisted-intent IO, advances the injected clock to exact
  expiry, and proves durable state remains empty. A third real-pipeline
  race holds the control mutex across that IO boundary, advances to exact
  expiry while commit waits for control, and proves the clock is sampled only
  after lock acquisition. Its commit probe requires both the COMMITTED state
  and the still-held mutex, making pre-lock clock and post-unlock CAS mutations
  fail.
  `tests/tui_receiver_dispatch_architecture.rs` builds production ownership
  from the Rust module graph rooted at `lib.rs`, `main.rs`, and binary roots.
  It retains declared logical module identities, including `#[path]` modules.
  Exact `cfg(test)` module, included-file, and item scopes are excluded; an
  undeclared Rust file defaults to production regardless of a misleading
  `tests`, `_tests`, or `test_support` name. Every such undeclared production
  file is an audited orphan root independent of its path; declared ordinary
  modules become receiver-reachable only through exact calls from a receiver
  root. The global AST symbol graph resolves exact cross-module aliases, UFCS
  owners, fields, and returned values without a same-basename fallback. Its
  declaration and export graph follows direct and nested public glob imports,
  terminates cyclic globs, honors local declarations, and fails closed on an
  unknown or colliding glob-owned type instead of guessing an identity.
  Function bodies add ordered lexical frames for block imports, type
  declarations, and variables: nested scopes shadow outer imports and unwind
  before siblings, while function, method, impl, alias, and struct generics
  resolve as local types before any named or glob import. Block-local type
  aliases retain their target, full ordered lifetime/type/const parameter
  sequence, type defaults, and generic substitutions at the definition scope.
  Arguments bind by the declared parameter kind, so a bare path parsed by
  `syn` as a type still occupies a const position and cannot shift a later type
  default. Explicit use-site type arguments override defaults; omitted defaults
  expand in parameter order and may refer to earlier parameters. An omitted
  parameter without a default remains opaque. Each active lexical alias frame
  combines the exact declaration with resolved supplied type facts. Finite
  same-alias arguments resolve before that frame guards default and target
  recursion, while a matching non-progress frame terminates true self or
  mutual cycles. Nearest declarations stop outer alias lookup, and unknown or
  ambiguous targets retain the fail-closed glob fact.
  Generic struct and tuple-struct field facts align lifetime, type, and const
  arguments against the declaration, resolve explicit types in the use-site
  module, and expand omitted or chained type defaults in the definition
  module. Field projections substitute those facts before deciding whether an
  exact controller, channel, or queue role is present.
  Qualified-self calls retain both type and trait identity in call targets,
  implementation nodes, and return facts, so two traits sharing one method
  name cannot overwrite one another. Non-test `cfg` alternatives that produce
  the same exact function or method node union every possible production call
  edge, violation, and return-type fact independent of source order. Return
  alternatives stay separate, so a forbidden canonical role in any possible
  branch is retained without combining unrelated facts into an invented type;
  exact `cfg(test)` items stay excluded. Ordinary method dispatch resolves a
  trait only when its exact canonical identity is visible through the local
  module, a named import, or the nearest finite module or block glob export
  graph.
  Local declarations shadow glob traits, and colliding glob traits do not
  create a guessed implementation edge. Typed function and closure patterns
  bind only the matching tuple, nested tuple, tuple-struct, struct, slice,
  reference, or or-pattern component fact. Tuple and tuple-struct suffixes
  after `..` project from the end; a slice `tail @ ..` retains the remaining
  sequence shape. Borrowing on an outer aggregate, a reference pattern, `ref`,
  `ref mut`, or match ergonomics reaches each projected field or component, so
  only owned queue iteration is consumption. Sequential `let` shadowing
  replaces the earlier fact after the initializer is analyzed, while
  alternatives merge only across `or` patterns and production `cfg` branches.
  Nested, `move`, and returned closures retain their own lexical variable
  facts, and an inner closure shadows outer bindings. The receiver-reachable
  graph rejects main- and selected-panel operations, interactive controller
  text/submit/queued-prompt methods, activity sampling or blocking waits, and
  Unix socket accepts and reads, including
  reads before job decoding. A separate semantic pass rejects
  canonical typed `InboundJob` channel or queue consumption in every declared
  or orphan production module, independent of receiver-like module names or
  call reachability. Receiver `iter`, `try_iter`, `into_iter`, and `for`
  iteration consume messages. Owned `VecDeque` `into_iter` and `for` iteration
  consume the queue, while borrowed `VecDeque` iteration and inspection remain
  harmless; unrelated channel and socket operations remain outside that global
  rule. The guard also counts exactly one production receiver tick call.
  Receiver-owned declarations separately reject canonical `JobSocket` fields
  through aliases and generic wrappers. Recursive type facts also reject the
  actual warm-panel authority shape (`Channel`, generation, and deadline)
  through component aliases and containing wrappers, without reserving generic
  `*Lease` names.
  Mutation fixtures cover unconditional test-looking modules, true test scopes,
  non-test platform alternatives and return facts in both source orders,
  neutral-name orphans, indirect interactive helpers, typed destructuring,
  nested and returned closures, cross-module aliases, qualified-self UFCS,
  same-named trait implementations in both source orders, module and block glob
  trait visibility, controller fields and return chains, Unix sockets,
  channels, queues, consuming iteration, endpoint representation, aliased or
  wrapped warm-panel authority, every main- and selected-panel access method,
  direct activity waits, and method-based timeout waits. Negative fixtures prove a
  qualified safe trait call cannot inherit its peer's forbidden edge, local or
  ambiguous glob traits cannot select a forbidden peer, unrelated channel and
  socket types stay harmless, and unrelated same-name methods and ordinary
  interactive controller APIs remain disconnected.
  The guard recognizes the exact typed outbound intent refresh
  `ServerClient::refresh_enabled_generation(ServerGeneration, WorkspaceId)`.
  Receiver status may also query registrations through
  `status_of` calling `ServerClient::live_tuis` with the snapshot generation.
  Only the shared client's typed `ControlRequest::LiveTuis` request crosses the
  socket boundary. The projection itself stays in the graph. Any other caller,
  a different payload, or a separate socket read fails the mutation tests.
  The crash harness may pause a recorded launch only at the direct
  `Preparation::spawn` call that reads `BRAIN_TEST_SPAWN_GATE`. Other paths
  to the gate and waits alongside it remain audited. Controller shutdown
  wrappers stay reachable through the shared stop implementation. Only the
  immediate wrapper may pass `true` and only ordered shutdown may pass
  `false`. Mutations cover the wrong mode, direct access to the private helper,
  unknown operations, and input injection in its body.
  Ordinary and recovery launches retain typed forwarding calls from preparation into
  `AgentController::issue_spawn` and from the worker into `spawn_prepared`.
  The guard classifies only the two exact forwarding callers with the inherent
  controller target and owned prepared-launch argument. The forwarding bodies
  and worker closure remain traversed. Separate production checks start at
  `App::poll_preparing_receiver_run` and `App::poll_preparing_recovery_run`.
  Each check requires every edge through
  `Preparation::spawn`, so an unused receiver helper cannot supply a missing
  call. Mutation fixtures read the actual preparing and worker source, then
  require detection of controller input and activity waits in their reachable
  bodies. Benign bodies remain allowed; changed callers, targets, argument
  types, borrowing and call shapes remain unclassified. Interactive joins
  still require `is_finished`; only ordered shutdown or teardown may wait.
  The composed durable tests use
  the real state store and App coordinator together rather than relying only on
  store unit tests. They explicitly cover freshness-first renewal, exact
  registration and frontend-specific binding evidence, durable rollback, FIFO
  tie-breaks, active-run exclusion, disable-during-pending and
  disable-during-active management, terminal correlation, atomic native-binding
  plus terminal commit, retry after both a binding mismatch and a deterministic
  SQLite write error, durable `/new` and `/restart` atomic conversation
  rollover and backlog isolation, a
  barrier-driven restart scan/claim race, disabled pending-control rollover,
  next-message resume, and no-focus behavior without fixed sleeps.
  Exact status tests distinguish a
  live disabled lease from an accepting lease. Actual parsed CLI start/stop and
  startup `--with-receiver -b` paths, plus keyboard-driven tasks and search
  palettes, prove both persistence directions and exact-workspace refresh
  wiring. A failed injected refresh proves committed intent remains successful
  and visible with a warning.
  Fixed-worker admission tests hold four partial bodies, prove a fifth
  connection waits while control remains responsive, and open 24 incomplete
  request heads without increasing the server thread count. An injected
  second-worker spawn failure proves the start gate rolls back before any
  partially received body is consumed.
  Injected-clock request tests advance the parse deadline across successful
  head and body bytes and the later response, proving drip progress cannot
  renew it without relying on sleeps. Separate injected-clock cases prove an
  expired parse phase cannot be revived, the two-second handoff cutoff leaves
  the response reserve open, and synchronized expiry after provider work does
  not enter durable state. A real SQLite lock test stages schema reconciliation,
  holds a competing writer, and proves receiver open installs the handoff busy
  budget before configuration or migration. Legacy Unix-stream step-clock
  characterization advances the same
  handoff deadline between successful frame bytes and acknowledgment bytes,
  proving continuous progress cannot renew it. Parser tests reject
  conflicting or repeated framing, unsupported transfer codings, invalid
  field names, malformed chunk sizes, forbidden framing trailers, and bounded
  chunk/trailer violations while accepting the exact supported chunked form.
  Framing-value cases reject vertical tab, form feed, and non-ASCII whitespace
  on both `Content-Length` and `Transfer-Encoding`, while accepting `SP` and
  `HTAB` optional whitespace. Extension-bearing chunks remain an explicit
  unsupported safe-subset case.
  Server observation uses deadline-bounded polling; lifecycle decisions use
  injected clocks rather than fixed timing sleeps.
  Receiver setup lock tests inject both clock and poll behavior: a held lock is
  released only as the poll advances to the deadline, and a free lock starts
  with an already elapsed deadline. Both must return timeout without snapshot
  or mutation.
  The complete real-process E2E launches personal and family fake TUIs into one
  generation, accepts exactly one signed message into each exact queue,
  orderly-closes family while retaining observable recording history, proves
  one unavailable family request adds no family or cross-routed personal job,
  accepts a fresh personal message in the same generation, then closes personal
  and bounded-polls process exit plus generation-artifact removal. The test
  injects an extra cross-routed job into a copy of the history and proves its
  exact-route assertion rejects that mutation. It contains no fixed sleep.
- **Read-only status after startup reconciliation.** `tests/status_read_only.rs`
  first applies the current automatic migration, then runs the compiled
  `brain server status`, selected `brain receiver status`, bare
  `brain receiver`, `brain receiver email` / `brain receiver phone`,
  `brain sync status`,
  `brain workspace list`, and `brain tasks doctor` commands. It
  snapshots every file type, Unix mode, regular-file byte sequence and SHA-256,
  symlink target, and recursively traversed referent before and after. Referent
  traversal records cycles rather than following them forever. Receiver status,
  details, and address observations allow only regular `state.db-shm` creation or
  coordination-byte refresh beside a selected or enumerated UUID database already
  present in the baseline, and a newly created zero-byte matching `state.db-wal`.
  Existing WAL bytes and all durable state remain exact. A shared observer rejects
  off-UUID changes, main database changes, nonempty new WALs, missing baseline
  databases, mode changes, and directory/symlink replacements. First observations
  are not prewarmed. Other status probes retain exact snapshots. The suite covers
  absent and active servers, symlinked machine/workspace paths, eight concurrent
  status commands, live control failure, and generation replacement. Socket and
  other entries include Unix type, device, inode, ownership, size, link count,
  and modification/change times, so same-mode replacement is visible. Before
  spawning the eight active probes, the test snapshots every candidate run log;
  it retains every child PID and proves that each exact matching log subset is
  unchanged afterward, including pre-existing names from PID reuse. It also
  compares the exact control-socket identity, checks that absent-server probes
  create no server state, and pins the receiver status rows, including `Owner` and `Activity`. Ownership and receiver unit tests cover exact TUI and workspace registration, incomplete lists, and background-only workspace leases. Mutation tests
  replace a socket with a same-mode socket and rewrite a same-size reused-PID
  log, proving both observers fail on the defects they guard. Exact lease-table
  tests prove both process and workspace status leave expired leases, authority revisions,
  and shutdown state untouched for the watchdog. This catches accidental
  redundant migration rewrites, config initialization, users transaction locks, skill rendering,
  state-DB/render-stamp writes, election, control-error suppression, and status
  pruning. Dedicated WAL fixtures also prove that sync status and tasks doctor
  do not checkpoint or otherwise mutate an existing SQLite database.
- **Shared-server control protocol.** `tests/server_control.rs` is split into
  focused codec, registration, and transition suites. It covers bounded
  newline-delimited JSON round trips, malformed and oversized rejection,
  multiple-frame rejection through a real stream, half-close handling,
  authoritative root and manifest validation, live-singleton validation,
  lease-only registration, heartbeat, receiver-enable update, unregister,
  non-sensitive snapshot, exact live-workspace ingress lookup, and stale
  generation refusal. The exact workspace-status request reports live lease
  receiver enablement without exposing peer workspace state. Deterministic real
  Unix-stream codec tests inject deadline observations between successful byte
  reads, successful byte writes, and flush, proving continuous progress cannot
  extend the total budget. A saturated real Unix listener proves the safe
  connector completes within a bound without a helper thread. A simulated
  lost accepted response proves an exact registration
  retry succeeds while competing lease IDs and changed identities remain
  rejected. The pure heartbeat classifier proves both missing and stale
  generations enter recovery.
  Real elected-starter wrappers exit once before publication with the token
  both retained and removed, then exec the real binary. Both cases prove
  retained-`Child` observation re-enters election inside the original deadline,
  without fixed sleeps or PID zombie assumptions.
  Production election followed by SIGKILL retains no external child handle;
  heartbeat recovery proves the published-child waiter reaps retained- and
  removed-token cases before replacement election.
  Injected parent handoff cleanup failure after publication proves waiter
  ownership transfers first, the cleanup error remains visible, and later
  retained- and removed-token SIGKILL recovery still replaces the generation.
- **Automatic sync safety (legacy engine).** `sync/args.rs` proves watcher pushes use one-way,
  non-deleting copy arguments; CSV/counter tests prove push-only reconciliation
  does not write remote-only state locally. UUID collision tests prove stable
  winners, mirror-order convergence, idempotence, composite dependency
  and free-text `see_also` rewrites, URL/substr preservation,
  deleted-reference fallback, project reverse-link
  regeneration, whole-operation schema refusal, retryable metadata
  publication, and task/habit counter floors through the real allocator. The
  CSV integration regression verifies an unchanged second pass performs no remote write.
  On the legacy engine, `tests/sync_repro.rs` additionally preserves four opt-in known-bug
  expectations: an uploaded Markdown ancestor replacing a later local edit,
  equal-date CSV edits losing to an earlier upload, overlapping machine
  snapshots losing independent fields, and an external editor save overwritten
  after CSV preparation. Two CSV controls run by default; the real-rclone
  control and the known failures run with `--include-ignored`. This is a
  reproduction suite, not evidence that those safety properties currently hold.
  See [the investigation](investigations/2026-11-04-sync-self-conflicts.md)
  for the observed failures, exact scope, and commands.
  `tests/sync_trigger_workspace.rs` drives the injected detached-child and
  production lock boundaries: exact canonical argv/UUID environment,
  fail-closed compiled-binary bootstrap, concurrent different-workspace entry,
  and same-workspace coalescing/following use bounded channels without fixed
  sleeps. `sync/trigger.rs` verifies completed detached children are reaped.
  `AppServices`-owned injected receiver sync clocks/readers/runners
  deterministically prove the 250ms status poll, journal-advance gate, five-second retry grace,
  three-attempt fallback, and completion push. A runtime unit test proves the
  gate transitions only from supplied observations. The clock-driven watcher-loop test proves stopping one workspace's
  watcher leaves its peer live; `tests/watch_local.rs` waits on callback
  channels rather than fixed sleeps.
  `sync/check.rs` separately proves schema-aware read-only identity, hybrid
  legacy compatibility, labeled baseline/local/remote parse refusal, themed
  warning output, and byte-stable refusal across every task-related store.
  `tests/watch_local.rs` exercises the real watcher callback in the default
  suite: macOS validates the one-second polling fallback, while other platforms
  use notify's recommended native backend.
- **PTY transport and scrollback** (`pty_pane/tests.rs`). Environment/profile
  isolation, `scroll_up`/`scroll_down` clamping, and bounded process-group
  shutdown escalation (`SIGHUP` -> `SIGTERM` -> `SIGKILL`, plus terminating
  descendants in the PTY process group that ignore `SIGHUP`). These
  spawn tiny real PTYs; this is the one place we let a child
  process in because it is deterministic and sub-second.
- **Text on the screen** (`pty_pane/replacement.rs`, `screen_text/tests.rs`,
  `tui/app_brain/tests/panel_screen.rs`,
  `tui/app_brain/tests/screen_surfaces.rs`). The panel's byte filter is tested
  as bytes in and bytes out: U+FFFD and a UTF-8 sequence cut short take a
  placeholder, as does one the end of the stream cuts (also checked in a real
  PTY), a character split across reads arrives whole, and stray bytes
  and escape sequences pass through unchanged. `pty_pane/narrow/tests.rs`
  narrows an emulator across wide characters on both screens and then edits the
  row, and one real-PTY test in `pty_pane/tests/screen.rs` does it to a running pane.
  `screen_text` tests cover the
  tab substitution and draw a second frame over a full row, so they prove what
  the backend is actually sent for half-width katakana sound marks, U+17D8, the
  columns a wide character covers and a wide character cut by the end of a row.
  `panel_screen` runs a small shell script in a real PTY as the agent panel and
  reads the drawn frame: faint text and its reset, scrollback a few rows up,
  the cursor block leaving with its row and returning, and the columns around
  U+FFFD, the sound marks and U+17D8, and a history character cut by the panel's
  edge on either side. `screen_surfaces` draws tabbed outside
  text on brain's views and overlays and checks that each tab keeps its column. A `render`
  test draws a picker row and checks that a mark stays with its letter under
  every highlight. `tui/app_brain/tests/manual_session/refusal.rs` checks the
  owning tab title with a tab character in a stopped-tab notice.
  `tui/draw_modals/wrap_tests.rs`
  does the same for a mark on the wrap edge of the message input, and for
  a sign after lam-alef there.

- **The agenda sync** (`tasks/agenda/tests/`, `tests/agenda_sync_cli.rs`). The
  decision is pure — `sync_markdown` over agenda text, CSV rows, and a fixed
  date — so the section-preservation guarantee is asserted as whole-document
  equality, not substring probes. The filesystem shell is tested against a
  `Targets` struct built from a `tempfile::tempdir()`, including PDF regen
  through a stub `markdown-to-pdf` that copies its input to `--out` so the test
  can read exactly what the renderer was fed. `tests/agenda_sync_cli.rs` drives
  the real binary end-to-end.

  **Unit tests are protected structurally**: under `cfg(test)` the
  `agenda_markdown_dir` fallback is a path that cannot exist, so a unit test can
  never resolve the machine's real `/tmp` and rewrite the developer's own agenda
  for today. `agenda::tests::defaults` guards that.

  **Integration tests must isolate it themselves**, because they link the
  library without `cfg(test)` and may spawn the binary. `HOME` and
  `XDG_CONFIG_HOME` do not redirect `/tmp`. Two patterns:
  `tests/verbose_cli.rs::isolate_agenda_dir` runs `brain env set
  agenda_markdown_dir=<tempdir>` once the workspace is ready, and
  `tests/habits_workspace_routing/support.rs::agenda_env` writes the value
  straight into the fixture's registry records.
- **The bundled skills ship no executable code** (`skills::embed`). A skill
  carrying a script would be a second implementation nobody can test from here,
  so the bundle asserts no `.py`/`.sh`/`.js`/`.rb` file reaches it.
- **The bundled skills invoke only bundled skills** (`skills::embed`). Every
  `` `/<name>` `` invocation in a bundled file must name a bundled skill, so
  core never hands work to a skill only one user's extensions provide. Paths
  and backticks that close an inline span are not invocations.

- **The bundled skills' command references** (`tests/bundled_skill_commands.rs`).
  Every `brain …` command named in any bundled skill is extracted — from code
  spans and fenced blocks only, so prose like "the brain is a directory" is not
  mistaken for one — and `--help` is run against each. A skill is an instruction
  an agent follows literally, so a renamed command has to fail here rather than
  in someone's session.
  Complete removal examples additionally traverse the real global parser and
  delegated task parser with every argument intact. Shell-variable templates
  have matching concrete vectors in `tests/skill_command_examples/parsing.rs`.
  `tests/skill_command_examples.rs` covers policies, batch targets, habit intent,
  fingerprints, lifecycle modes, global workspace selection, and illegal option
  combinations. Validation beyond clap runs the compiled binary in a temporary
  ready workspace with an isolated registry, actor, environment, and agenda
  directory; refused commands and previews preserve canonical bytes. The skill
  contract guard prevents fallback to direct row/project-array edits and requires
  preview-bound consent, native recovery, and incomplete conversion reporting.
  `installed_deletion_skill_contract` runs the compiled binary's real
  `skills sync --all-workspaces --json` in that isolated registered workspace,
  then reads regular Markdown from `.agents/skills` without following frontend
  links. It checks native removal/routing in installed todo, triage and
  second-brain files, retained rendered extension content, unchanged extension
  source bytes and canonical task/project bytes. Installed and source removal
  commands share the same full-argv extraction, concrete vectors and parsers;
  the skills-sync example separately asserts the real outer parser's flags.
  A long-help guard covers native completion and agenda refresh, preventing
  stale instructions that delegate the native mutation to an agent.
- **The ported task commands** (`tasks/mutate/tests/`, `tasks/backlog/tests.rs`,
  `tasks/scan/tests.rs`, `tasks/rules/tests.rs`, `tasks/habits/tests.rs`,
  `contacts/tests.rs`). Each is a pure decision over CSV rows and a fixed date,
  so the tests are tables in and values out. The boundaries are what they
  actually assert: which defers carry a penalty, which chunk cascades, what the
  lint fixes versus only flags, when a parked task counts as superseded.

## What we deliberately don't test

- **The interactive event loop.** `TuiRuntime` opens `/dev/tty`, toggles raw
  mode, pushes kitty flags, spawns the selected agent PTY, and runs the panel
  loop. We test its lifecycle and recurring order through pure stage models. An
  injected post-registration application-setup failure uses the production
  partial-start owner and proves server-lease teardown completes without a
  terminal or sleep. We test the terminal lifecycle through
  injected headless operations, and the pure
  application logic it calls (`handle_key`, `App::*`, `focus_*`,
  `panel_borders`, `key_to_bytes`, the render helpers); we don't drive a real
  terminal or a live Claude/Codex/pi provider process.
- **Exhaustive Ratatui frame snapshots.** We normally assert on the `Line`s we
  build. Narrow App/render regressions additionally prove modal containment and
  cross-view failure visibility, since testing a styled line alone cannot
  catch a message sent to a surface the active view never renders. Drawn-frame
  tests also cover the display rules under "Text on the screen", which a built
  `Line` cannot show.
- **`std::process::Command` / system `open` / `osascript`.** Spawning
  Finder, the editor tab, or the agent CLI is not a unit. We test the pure builders
  (`finder_target`, `edit_shell_command`, `iterm_new_tab_applescript`,
  `build_llm_command`), not the spawn.
- **Real agent-provider behavior.** The Rust suite executes the exact installed
  lifecycle commands against temporary roots and SQLite databases, and
  loads the real pi extension in a fake host harness. It does not send a prompt
  to a live Claude, Codex, or pi provider. Provider event emission remains the frontend's documented
  contract, not behavior Brain can manufacture or verify in isolation.
- **Tautological defaults / getters.** `Bucket::Projects.label()` returns
  `"Projects"` — we keep one stability check, not a battery of getter
  tests.
- **"Does it compile" smoke tests.** `cargo build` covers that.
- **Personal data in repository changes.** Keeping identity, private paths,
  private URLs, and user-specific context out of committed skills, source,
  docs, scripts, tests, fixtures, and templates is a **review obligation**, not
  a test. A
  substring-matching guard would have to commit the very personal data it
  protects into this public repo — see "Why there is no automated personal-data
  guard test" in [decisions.md](decisions.md). For the exact reviewed branch
  base, inspect the complete name-status list and every added line in the full
  diff. Check names and identifiers, email and phone values, organizations and
  customers, domains and internal hosts, private URLs, absolute home paths,
  private product or project names, and user-specific prose. Confirm expected
  examples are neutral fixtures. If automation is desired, keep the private
  denylist outside the repo in a local hook or private CI secret.

**Durable receiver delivery model.** `state::receiver::tests` covers frozen
SMS and email envelopes, serialization round trips, redacted Debug, exact
authenticated-ingress outbound sender persistence outside the compatibility
JSON frame, config-independent completion, legacy NULL terminalization,
recipients, and email lineage, whole-set
recipient rejection,
serialized-envelope validation, every provider-result branch, one/five/30-minute
retry delays, permanent-category terminalization, attempt exhaustion, deadline
equality, the scheduled Resend 24-hour boundary, and terminal Twilio ambiguity.
Its schema suite covers v12 create and repair, one row per job and semantic
response kind, optional-column ordering, full normalized canonical-table
fingerprints, stale managed-index rebuilding,
duplicate uniqueness failure, nonblank provider acknowledgements,
privacy-preserving v12-to-v11 downgrade, complete prior-shape validation,
transcript retention, malformed lease repair, and immediate-writer ordering in
both directions. The down-up round trip proves the exact schema-v11 job column
order and data survive while `response_sender` and both v12-only tables are
removed before version 11 is recorded. Mutated-schema cases retain an older
checked clause or managed index while independently removing or changing state,
lease, provider-IO, foreign-key, uniqueness, and cleanup invariants, then prove
same-version rebuild, idempotent reopen, and down-up compatibility. They also
remove checks, provider uniqueness, the conversation foreign key, and each
managed index to prove downgrade reconstructs exact old-reader behavior. Malformed source
rows prove the database transition rolls back without a v11 stamp. It reconstructs the exact pre-Task-3 v12 table from commit
`0473434`, preserves its envelope, then proves claim, IO start,
acknowledgement, and final job completion. Repair tests also prove that a
malformed active semantic response, including a pre-frozen-sender final answer
or corrupt oldest generic row, terminalizes its matching job and cannot block a
later valid delivery.
Raw-value corruption cases cover malformed delivery and attempt IDs, response
kind and state, negative counts and retry/lease/created/updated times, lease
pairing, provider-IO, and terminal reason fields before typed decoding. Oldest
ready and due-retry fixtures prove deterministic terminal repair, read-only
status before reconciliation, later FIFO advancement, and idempotent startup
reopen.
Collision fixtures give another valid delivery ownership of the first stable
UUIDv5 repair identity and then all eight bounded identities. They prove
deterministic alternate selection, no semantic duplicate, delete-and-terminalize
exhaustion, idempotent reopen, later FIFO advancement, and v12 down/up safety.
The startup migration registry pins 0.85.0 directly after
0.84.22. Atomic answer-ready runtime tests cover exact transcript, binding,
outbox, cleanup-fence, and claim-release behavior. Delivery tests add concurrent
oldest-due claim equality, exact stale and duplicate result rejection, retry
schedule and exhaustion policy, safe pre-spawn release, Resend and Twilio
restart outcomes, immutable envelope/evidence/transcript preservation, bounded
response parsing, exact provider identifiers, byte-identical Resend replay,
bounded and redacted Resend conflict parsing, provider-specific HTTP 5xx,
exact curl 5/6/7 pre-provider retry classification with conservative neighbors,
nonblocking queue publication, safe unsent-publication rollback, queue
saturation, cancellation, lost results, fresh-App reconciliation, and
independent next-job progress without sleeps or network.
The final producer characterization drives each real Claude, Codex, and
pi completion producer from its exact artifact through one atomic
transcript append and `answer-ready`, then through the same frontend-neutral
provider reservation and acknowledgement to `done`. Worker-construction
coverage proves an unavailable executor publishes one bounded durable attempt
and cannot immediately reclaim the same row.
Task 4 adds mandatory replay-window tests at exact 24-hour equality and after
offline restart, missing-row/table repair across same-version and down/up paths,
legacy-notice migration at repair and runtime reconciliation, atomic `/new` and
multi-drop `/restart` response intents, frozen-authority fallback/no-fallback,
generic concurrent delivery claims, obsolete-API structural checks, and themed
privacy-redacted status counts for every durable phase. Review-fix coverage adds
all-kind missing-row/table and valid-generic repair/down mapping, same-version
fallback-column repair, terminal-result rollback on fallback insert failure,
restart/concurrent at-most-once fallback creation, recursion fencing, read-only
legacy/no-file status, stable terminal-reason counts, and content-free tick
diagnostics. The second review fix adds an insert-only SQLite trigger proving
runtime legacy-notice rollback and exact retry, acknowledged-fallback repair and
down/up durability with stale-result rejection, and a structural guard that
keeps the delivery schema coordinator thin.

The BR-18 cutover closes with two compiled restart matrices. The orderly matrix
seeds or drives every durable phase, directly invokes receiver-runtime shutdown
and generic controller shutdown on the originating `App`, asserts the immediate
durable outcome and generic shutdown, then constructs a fresh `App` and drives
production receiver decisions from the reopened
workspace database. Every nonterminal row proves safe resumption or explicit
terminalization plus advancement of a later queued job. Every terminal row
proves no replay plus advancement of a later queued job. Retained fresh-App
recorders directly distinguish agent launches, provider reservations, and
provider starts from database-only state changes. A separate crash matrix drops
the origin without orderly shutdown and repeats the reconstruction. The recovery row runs this
reconstruction independently for Claude, Codex, and pi through
`AgentController`, including exact native-session restoration.

| Durable phase | Restart outcome and primary coverage |
| --- | --- |
| `queued` | The fresh App claims the oldest immutable database row and later FIFO work advances. Directly covered by `receiver_durable_reconstruction_matrix`; acceptance/claim tests remain focused support. |
| `claimed` | Claim expiry releases the departed owner, the fresh App resumes from database authority, and later FIFO work advances. Directly covered by `receiver_durable_reconstruction_matrix`; `receiver_durable_shutdown` remains focused support. |
| `launching` | The fresh App waits out durable launch ambiguity, then resumes or terminalizes explicitly without replay and advances later FIFO work. Directly covered by `receiver_durable_reconstruction_matrix`; slow-launch and shutdown-fence suites remain focused support. |
| `launched` | The fresh App does not launch the original inbound turn, terminalizes the binding-free stale launch through durable policy, and advances later FIFO work. The retained transport recorder directly proves the absence of an original-token recovery or content replay. Directly covered by `receiver_durable_reconstruction_matrix`; process-restart suites remain focused support. |
| `accepted`, `processing` | The fresh App launches exactly one recovery for the original token, resumes the exact native session, never includes the original inbound content in any launch, and advances later FIFO work after completion. Directly covered by `receiver_durable_reconstruction_matrix`; process-restart suites remain focused support. |
| recovery | After direct orderly receiver and generic controller shutdown, and separately after crash-only drop, a fresh App reconstructs Claude, Codex, and pi recovery through `AgentController`, preserves the exact frontend and native session, completes, and advances later FIFO work. Directly covered by `receiver_durable_reconstruction_matrix` and `receiver_recovery_frontend_matrix`. |
| `cleanup-gated` response | The fresh App proves the exact cleanup owner stale, acknowledges native/artifact cleanup, promotes the durable response, and advances later FIFO work. Directly covered by `receiver_durable_reconstruction_matrix`; cleanup restart suites remain focused support. |
| `answer-ready` | A fresh delivery worker performs exactly one provider reservation and start for the immutable response, then later FIFO work advances. Directly covered by `receiver_durable_reconstruction_matrix`; completion-answer and delivery suites remain focused support. |
| `delivering` | The fresh App reconciles expired durable provider IO by provider policy with zero immediate provider reservations or starts, then advances later FIFO work without the old worker. Directly covered by `receiver_durable_reconstruction_matrix`; delivery-store restart tests remain focused support. |
| `retrying` | The fresh App performs exactly one provider reservation and start for the due frozen-envelope retry, finishes once, and advances later FIFO work. Directly covered by `receiver_durable_reconstruction_matrix`; delivery reopen tests remain focused support. |
| `acknowledged` | The fresh App preserves the exact acknowledgement with zero provider reservations or starts and advances later FIFO work. Directly covered by `receiver_durable_reconstruction_matrix`; post-ack suites remain focused support. |
| `failed`, `done` | Before later work is admitted, the fresh App records zero agent launches for either terminal row; it then advances the newly queued follower without replaying terminal content. Directly covered by `receiver_durable_reconstruction_matrix`; terminal and acknowledgement suites remain focused support. |

The composed HTTP-to-state suite accepts a human-formatted SMS receiver and a
whitespace-padded email receiver, then proves authentication persists the
canonical sender and completion advances transcript, outbox, cleanup, and job
state with that immutable identity. Defensive completion tests prove every
noncanonical or malformed persisted sender, including mailbox case, padding,
display delimiters, multiple at signs, invalid local-part dots, and malformed
domain dots or hyphens, becomes an unclaimable terminal outcome in render,
decode, repair, and completion. The composed App suite deletes sender configuration after acceptance
and proves the answer still commits with the frozen identity. The composed state suite
proves that missing trusted email recipients atomically produce a terminal
authorization outcome, advance transcript and cleanup authority, survive reopen
replay, and never enter the provider claim lane. Completion tests also drive
invalid accepted SMS recipients, email recipients, provider email IDs, and
blank optional Resend message IDs through the real transaction. They become
durable terminal `invalid-request` outcomes, survive restart and duplicate
replay without another transcript or delivery, and release later FIFO work.
Injected store failures remain rollback errors. Runtime and downgrade cleanup
tests substitute symlinks for both response and receiver-observation ancestors,
and the shared helper also substitutes an ancestor above the cache root. They
prove no outside deletion, retained runtime authority or failed downgrade with
schema v12 intact, and successful exact cleanup after restoration. Schema-v13
cutover tests also cover pending-row upgrade from every valid v12 job state,
cleanup-free and cleanup-fenced gating, exact-envelope idempotence, rollback for
a different valid envelope with the same token, kind, and state, malformed
envelope rollback, conflicting or declined-write rollback,
partial-table down repair, direction-idempotent round trips, private-path-free
migration errors, exact v12 reconstruction without agent replay,
obsolete-column removal, and immediate-writer ordering against a concurrent
schema mutation. The
deterministic cleanup hooks also replace the original leaf after quarantine
identity verification, remove it after open before the entry stat, interrupt
before quarantine verification and after identity verification, and
reintroduce the original after a missing rename. Exact-test child processes set
umask `0777` without racing the main suite and inspect, without chmod, that
`mkdirat(0700)` produced mode `000`. They prove normal cleanup and interruption
immediately after mkdir both recover, including after a real App restart, while
a portability seam makes no-follow path chmod return `EOPNOTSUPP`. Further
crash seams cover an artifact moved while its quarantine is pending, the exact
boundary after atomic active-phase promotion, and the empty active directory
after artifact unlink. They prove pending artifacts promote before unlink,
pending empties retry under ordinary and restrictive umasks, and active empties
with original-name reappearance retain authority without deleting the
replacement. Non-panicking runtime and v12-downgrade hooks also recreate the
original leaf after artifact unlink. They prove the final descriptor-relative
absence fence returns an identity error, preserves the active empty quarantine
and database authority, and persistently blocks a retry from deleting the
replacement. A final
race hook replaces the quarantine's artifact after identity verification and
proves the immediate pre-unlink inode check retains both private data and
cleanup authority. These cases prove the original-name replacement is never unlinked, interrupted
artifacts are rediscovered after restart, runtime and downgrade retain authority until every
matching artifact is gone, unsafe retries remain persistently blocked, and
exact-name absence is idempotent. Malformed matching quarantine names and more
than eight matches prove bounded discovery fails closed without deleting private
data. Unrelated-entry pressure proves each discovery visits at most 256 total
directory entries rather than bounding only matches.

The legacy-socket cutover suite has separate deterministic seams before its
liveness decision and after its quarantine rename. It proves a raced socket
replacement remains at the exact legacy pathname, including when a later leaf
wins after immediate or restart restoration. Both post-link cases remove that
later leaf on the next simulated restart and prove the retained quarantine
authority restores the original socket inode automatically. An interrupted
moved replacement and an interrupted empty quarantine recover on restart, and
a deterministic parent-directory swap proves the held, validated descriptor
keeps recovery, liveness, and removal in the original directory rather than a
replacement symlink target. A raced socket symlink receives no connection. FIFO and symlink singletons must
finish within the test budget, while FIFO, symlink, and 33-byte singleton leaves
all preserve the socket as untrusted. The process-level migration fixture gives
a retained older listener its matching live singleton, rather than treating a
listener alone as older-TUI authority.

The
receiver privacy policy
recursively discovers authenticated HTTP, provider, state, App, and App-service
Task 3 suites. Its identifier-aware assertion scan tracks local aliases and
rejects raw values hidden in tuples, Debug formatting, implicit format capture,
or mixed with a length proof, while content-free count identifiers remain
valid. Every audited assertion uses a fixed-message boolean, digest, length,
count, or field-presence proof instead. The assertion scanner also covers
`debug_assert` variants, destructuring and adversarial neutral aliases,
named format arguments, nested and field or index assignment, match and for
bindings, interpolation and debug macros, and misleading `is` or `has` names.
The same dynamic scan rejects private values in `panic!`, `println!`, and
`eprintln!` in future nested receiver, provider, and App delivery files while
allowing content-free fixed diagnostics.
It balances the source prefix before an assertion so syntax-tree value flow
still covers an open block and every later match arm. No method name or
projection-chain shape is treated as a content-free proof. A method call on a
private value remains private unless a top-level boolean comparison or another
independent structural proof makes the assertion content-free. Discovery evaluates full relative paths,
including the filename of future nested receiver, provider, and App test paths,
without a name-only safe allowlist.
`tests/module_structure.rs` recursively
discovers receiver state, provider-delivery, App services, and composed App
production modules
for its size guard. Its lexical counter masks strings, raw strings, characters,
and nested comments, then excludes test-only attributed items, fields, and
variants, including stacked and composed `cfg` predicates. It resumes counting
later production after generic angle-delimited commas, ordinary commas,
semicolons, and braced targets. The structural suites are split into cohesive
lexer, discovery, accounting, policy, and syntax modules. The formerly
1,086-line completion suite is a thin include root with answer-record,
terminal-outcome, replay/FIFO, cleanup, and transaction-integrity modules.
Guards cap every part at 400 lines and keep the privacy policy split. They also
reject the former always-false completed flag and unreachable observation-only
answerless cleanup branch. The delivery cleanup table contract stays in its
focused schema module.
Privacy suite sizing uses recursive `.rs` discovery below the full privacy test
directory, with only the explicit `fixtures` subtree excluded. A mutation makes
`task_three_assertions/mod.rs` 401 lines while `syntax.rs` and `taint.rs` remain
nested siblings, proving every current and future split part enters the guard.

## Test layout

| Location | Scope |
| --- | --- |
| `src/<module>.rs` → `#[cfg(test)] mod tests` | Pure-function unit tests for that module's branches (paths, settings, config, open_target, picker, palette, confirm, render, session, entry). |
| `tests/module_structure.rs` | Directory-wide architecture guard: every tracked Rust test location under `src/` and `tests/` must use behavior-owned section filenames, never `part_<digits>.rs`; failures enumerate every offending path. Large suites retain shared lexical fixture scope through a parent `include!` list and a sibling `*_sections/` directory. The receiver guard recursively discovers model, schema, completion-store, and delivery-store modules, excludes exact inline `#[cfg(test)]` items from the production budget, and resumes counting later production. It also bounds the split completion and privacy suites, keeps the completion root thin, rejects the obsolete answerless completion branch, and applies the production bound to the producer-matrix and native-cleanup fixture modules. |
| `tests/tui_construction_boundary.rs` | Command-to-runtime seam: owned `TuiLaunch`, a lifetime-free `App`, no retained task clap command, no obsolete receiver launch argument, a focused startup builder module, and no TUI-root `PanelSide` re-export. |
| `tests/tui_dependencies_architecture.rs` | Directory-wide TUI dependency seam: production imports name their owner path explicitly, production modules cannot obtain sibling APIs through `use super::*`, and `tui/mod.rs` has no wildcard child re-exports. It also pins the lifetime-free App, sole overlay and receiver ownership, and one-request `run_tui`; token-aware self-fixtures cover direct and grouped use trees, arbitrary `pub(...)` visibility, lifetimes versus character literals, each forbidden spelling, and external test-module classification. |
| `tests/tui_state_aggregates_architecture.rs` | Focused-state seam: exact owner-body extraction pins private Context/Tasks/Brain/Shell/Services/Status representation and the `SyncEngineService` that groups the v2 engine, the sync routing, the pending legacy request, the binding source and its check deadline, the lease and the runner-restart memory under one `AppServices` field, including the six semantic AppServices effects, and App's exact eight-field composition. It rejects duplicate or flat App declarations across visibility forms. Outside `tui/state/`, direct or aliased representation access and single-owner App forwarding through transitively referenced transparent local bindings are forbidden; focused handlers/renderers and semantic aggregate surfaces are required. Synthetic fixtures cover alternate visibility, typed/parenthesized alias chains, lexical shadowing, dead bindings, and forwarding evasions without rejecting cross-owner mediation. |
| `tests/tui_receiver_runtime_architecture.rs` | Receiver ownership seam: `App` owns one `ReceiverRuntime`, none of the former receiver-local fields, and no TUI module outside `tui/receiver/` accesses the representation directly. `ReceiverRuntime` retains only intent, freshness gating, transient durable-run effects, and bounded cleanup effects. `AppServices` retains the cross-feature sync effect adapter and nonblocking receiver-attachment coordinator behind semantic operations; the guard rejects those effects, workspace paths, journal/current-state reads, filesystem/process APIs, and detached sync launch from the receiver runtime. A provider-delivery scan also rejects public direct `send_sms` or `send_email` bypass APIs and requires the typed executor seam. |
| `tests/tui_receiver_dispatch_architecture.rs` | Durable dispatch seam: an exact `cfg(test)`-aware Rust module graph defaults undeclared files to production and audits each as an orphan root while preserving declared module identities. A global symbol graph completes imports and aliases across every production source before collecting definitions, then follows exact receiver-owned call edges through neutral helpers, cross-module aliases, qualified-self UFCS, fields, and controller-return chains without same-basename guessing. Ordinary and qualified-self calls, trait implementation nodes, and method return facts canonicalize a generic aliased self type to its underlying identity while retaining the exact trait; direct and inherent methods remain distinct. Ordinary trait visibility follows exact named imports plus finite module and lexical glob exports, honors local shadowing, and refuses to guess across colliding traits. Type roles resolve modules, named imports, direct and nested public glob imports and re-exports, aliases, and generic arguments to exact production symbol identities. Function bodies add lexical frames for block imports, local type declarations and aliases, ordered variable bindings, and function/method/impl generics. Block aliases retain definition-scope targets, substitutions, defaults, and the full lifetime/type/const parameter sequence. Arguments bind by declared kind, including ambiguous bare const paths; explicit types override defaults; omitted defaults may refer to earlier parameters; omitted no-default parameters remain opaque. Generic struct fields align declaration parameters with explicit use-site types and definition-scope defaults before projection. Active alias frames combine the exact declaration with resolved supplied type facts. Finite same-alias arguments resolve before default and target recursion is guarded, while matching non-progress frames terminate self and mutual cycles. Nearest declarations shadow outer aliases, sibling blocks do not inherit one another, and local or generic types resolve before imports and globs. Sequential bindings replace same-scope predecessors only after initializer analysis; `or` patterns alone merge lexical alternatives. Tuple and tuple-struct rest suffixes map from the end, slice rest bindings retain sequence shape, and outer/ref-pattern borrowing propagates through projections. Alias, default, and export graphs terminate cycles, and unknown or ambiguous glob-owned type operations fail closed, so receiver-local same-named `AgentController`, `App`, `BrainPanelState`, and `InboundJob` types remain harmless while canonical aliased, qualified, module-globbed, and block-globbed Brain types stay guarded. Only the exact typed `ServerClient::refresh_enabled_generation` target is a control-capability boundary; every other `ServerClient` method stays receiver-reachable. The call graph rejects reachable main-panel input, selected-panel takeover, queued prompts, activity sampling, direct or method-based activity waits, Unix socket acceptance or reads before or after job decoding, and broad dead-code masking. Exact `Condvar` coordination remains allowed. Independently, a global semantic pass rejects canonical typed `InboundJob` channel or queue consumption in declared and orphan production modules while allowing unrelated channel/socket code, safe-trait peers, unrelated same-name methods, and ordinary interactive APIs. Receiver-owned declaration facts reject `JobSocket` and recursively recognize actual warm-panel authority from its `Channel`, generation, and deadline types through aliases and wrappers, without classifying unrelated lease names. Mutation fixtures cover every forbidden controller and panel operation, both direct and method timeout forms, queue and channel consumption, warm authority ownership, plus their harmless interactive, transient-effect, `Condvar`, and watchdog peers; durable controls compile in the live coordinator, and production source contains exactly one receiver-consumer tick. |
| `state::receiver::tests` + `state::database::configuration_tests` | Durable job/conversation identity, semantic UUID token canonicalization and collision-safe bounded reconciliation with full transaction rollback, lifecycle evidence, pure recovery decisions at exact deadline boundaries, separate launch/recovery budgets, authorization-time and saturated deadline arithmetic, lifetime versus current-attempt observation evidence, non-destructive FIFO claim bundles, queued-restart claim exclusion, post-spawn replay fencing, one live workspace claim shared by ordinary and recovery paths with exact-expiry release and rejected-call preservation, globally oldest recovery gating, exact cleanup-pending acknowledgement including complete-tuple frontend/actor/channel mismatch rejection and dead-PID restart proof, ownerless recovery expiry after reopen, exact recovery-failure terminalization, automatic BR-16 notice migration into the generic outbox with cleanup independence, deterministic separate-handle writer serialization, exact-owner launch CAS, atomic claim of an already-persisted recovery plus failed-CAS preservation, exact live-session observation transactions, generic-transition rejection of progressed retry origins, bounded ordinary planning-only retry, unified terminal evidence and artifact completion, future-skew monotonicity, complete receiver-registration tuple attribution, crossed-placeholder and crossed-conversation rejection, Claude equal-ID proof versus rotated Codex binding, provider-first deduplication, atomic queued capacity, concurrent final-slot admission, transcript preservation, scope checks, numeric safety, foreign keys, reopen persistence, conservative mixed-provenance v9-to-v10 repair, v12 semantic-delivery repair and v12-to-v11 no-replay downgrade, v10 recovery down to v9, v9 down to v8, and receiver-specific pre-migration SQLite lock budgeting. |
| `tui::receiver::planning_tests` + `tui::app_brain::tests::receiver_durable_attachment_prompt` + `agent::adapter_tests::contract` | Table-driven Claude/Codex/pi rendering from an already-authorized Fresh/Resume choice: empty transcript, UTF-8-safe newest-context truncation, complete localized path records with honest omission, composed post-staging prompt and shell-command bounds, and both fresh/resume command translations with a non-blank initial prompt. The all-frontend matrix also proves no transport input follows launch and a busy main controller remains untouched. |
| `tui::receiver::{session_tests,failure_tests}` | Unique isolated-run identities distinct from the main TUI, exact fresh/resume session ownership, explicit fallible registration cleanup with best-effort Drop fallback, main-lineage preservation, concrete shutdown diagnostics, and controller/session/durable retry rollback for planning, registration, and proved synchronous spawn failure. The retryable failure type excludes post-spawn allocation. |
| `tests/startup_migration.rs` | Compiled ordinary-startup reconciliation plus explicit downgrade for lifecycle integrations and receiver schemas v6/v7/v8/v9/v10/v11 across every registered workspace that already has a state DB, including damaged-state repair; receiver migration alone targets existing DBs, while full current startup may create an empty managed-skill receipt DB; tests require that it invents no sessions or jobs. Help/version remain side-effect free. Adjacent 0.84.7/0.84.8 tests prove upgrade reconstructs either missing cleanup identifier only from one exact registration/session and conversation/job attribution match, preserves terminal redrive and exact acknowledgement across reopen, refuses wrong acknowledgement, and releases the exact registration and lock only after the right acknowledgement. Ambiguity, effective-session mismatch, and every unique frontend, actor, or channel mismatch for both missing halves fail closed without redrive or resource release. Downgrade makes cleanup-pending recovery non-replayable while retaining its exact tuple and locks. The adjacent 0.84.11/0.84.12 boundary owns only the finite notice lease columns. The state receiver suite separately proves v11 notice down to v10, v10 recovery down to v9, and the v9 every-state down-to-v8 old-claim round trip. |
| `tests/startup_migration/manual_session.rs` | Real installer dispatch for v14 upgrade, current-version table/index repair, byte-identical healthy-state reconciliation, idempotent v14-to-v13 downgrade, preserved native history and receiver v13 DDL, composition with the receiver v13-to-v12 chain, and receipt-created peer DBs without manual/native sessions. |
| `tests/entry_collect.rs` | `entry::collect` against real temp directory trees, including the `capture/` in-basket, walked like any other bucket and **verbatim**, so a user's spaces, capitals, and nesting survive into the match text, and the opt-in `collect_with(Hidden::Include)` walk that the tree's hidden-files toggle uses. |
| `tests/root_resolution.rs` | `parse_config_root` + `expand_tilde_with_home` composed the way `brain_root` relies on. |
| `tests/receiver_url_cli.rs` + `command::server::receiver::{url,details}::tests` | Compiled-binary webhook-URL reporting with no server ever started: both channels by default, `--sms`/`--email` narrowing (`--sms --email` means all, not a conflict), **every `-w` printing the same machine-wide URL** with no ingress in it, a machine-global write under `-w` saying so and then being visible everywhere, a missing `brain_receiver_public_url` naming both ways to set it instead of printing a headless URL, and bare receiver plus `receiver status` reporting the same redacted durable summary. Missing peer state renders unavailable and an available seeded database remains byte-identical. Pure tests cover channel selection, semantic-theme and deterministic plain work rendering, TUI flash parity, privacy, the routing rule, and trailing-slash normalization. |
| `state::receiver::tests::{work_summary,lifecycle_logging,launch,control_delivery,delivery_fallback,delivery_corruption}` | One read-only finite summary with selected-workspace delivery aggregation, `attempt_kind`-gated recovery, malformed/unavailable-state honesty, and post-commit lifecycle coverage. Tests pin typed rejection of unknown delivery/job lifecycle states, combined acceptance plus progress, control answer readiness, malformed-response and expired-retry delivery plus terminal pairs (including claim-time and pre-I/O reconciliation), rollback silence, privacy, and explicit unavailable enrichment that never suppresses a core event. |
| `tests/config_portable_identity.rs` + `settings::portable::tests` + `settings::vars::tests` | The three config variables the portable roster answers. End-to-end: a real `brain receiver setup` (which writes only `users.json`) makes `config list`/`config get` report the phone and email it authorized rather than `(unset)`, the table names `users.json` and `brain user`, an unconfigured workspace still reads `(unset)`, and `config set` on one of the three is refused with the commands that work. Pure tests cover roster collection (inbound-allowed only, deduped, roster order), blank/absent response addresses, the roster outranking a stale legacy value, a legacy value still answering an empty roster, an unreadable roster never hiding the rest of the table, and the refusal landing before any write. |
| `tests/root_creation.rs` | First-use workspace setup: a workspace registered on another machine has its root created, its manifest written from the registry UUID **when no sync is configured** (a configured remote's manifest is adopted instead — see `sync::identity::adopt`), and `capture/` + PARA + task/habit CSVs + counters seeded; a root under a *missing parent* is reported rather than invented; re-running rewrites nothing and leaves user content alone. The pure halves (`root_setup`, `startup_sync_direction`, `performs_setup_sync`) are unit-tested in `workspace::initialize`. |
| `tests/persona_cli.rs` + `personalization::{personas,store,command,onboarding}::tests` | Compiled-binary per-user personas: writing one member never disturbs another, `show`/`get`/`list` address the right person and mark the local one, a member with no entry still appears as `(unset)`, an unknown user ID is rejected by name, a schema-1 file migrates onto the reading machine's local user and rewrites keyed, and a headless command reports a missing persona on stderr without failing or skipping its own work. The pure halves (keyed parse/migration, roster block, prompt gate, notice wording) are unit tests. |
| `tests/env_cli.rs` + `env::breakdown::tests` + `env::render::tests` | Recursive dotted get/set, secret-free confirmations, rejection of an unknown `default_agent_frontend` without disturbing the stored value, the reason given for `opencode_cmd` and an OpenCode default, and the `brain env` breakdown: machine-global rows are exactly the non-`workspaces` top-level keys, every registered workspace gets a block resolved against its own root (never a peer's value or default), an undeclared global still lists, a non-selected workspace's secret renders `(set)`, and the pure renderer's section order, default/selected labels, shared name column, `(unset)`/`(empty)` states, and legend footnote. |
| `tests/workspace_cli.rs` | Compiled-binary workspace registry behavior with isolated `HOME`, `XDG_CONFIG_HOME`, current directory, and roots: manifest-aware create/attach, persistence failures, record-preserving mutations, selector/validation errors, deterministic `NO_COLOR` list output, and non-destructive removal. `workspace list` reports feature health for every registered workspace, `-w` narrows it to one, and a workspace still needing setup renders a note instead of failing the listing. |
| `tests/workspace_readiness.rs` | Exhaustive bootstrap policy, strict manifest validation, interactive/headless readiness, repair, and first-create-to-next-command flow. |
| `tests/workspace_requirements.rs` + `tests/workspace_requirements/` | Central required/optional matrix, fail-closed malformed sync/receiver fields, portable receiver mappings, advisory capability health, redaction, exact selected-record isolation, and focused shared fixtures. |
| `tests/status_read_only.rs` | After priming the common automatic migration, filesystem snapshots prove workspace list, sync status, tasks doctor, and server status remain exact, while receiver observations allow only the documented UUID-scoped SQLite coordination artifacts and preserve durable state, including symlink and live-process cases. |
| `tests/workspace_registry_migration.rs` | Legacy flat-env conversion, exact backups, matching first manifest, idempotence, valid-registry portable-policy upgrade, and persistence-failure preservation. Plus the **machine-global hoist upgrades (v2 → v3 → v4)**: an ordinary command hoists `markdown_to_pdf_path` and then `brain_receiver_public_url` into the machine-global map and strips every record copy, several configured paths collapse onto the first canonical workspace, a machine that never set one gains no global map, the exact previous bytes are backed up once and a rerun is a no-op, every workspace then resolves the one value, and a read-only `workspace list` reads an old schema without rewriting it. The `receiver_origin_upgrade` section proves the **v3 → v4 receiver-origin hoist**: a machine that already configured a receiver has its per-workspace origin hoisted by the next ordinary command, credentials and each workspace's routing number stay in their records, the exact previous bytes are backed up once, and afterwards every `-w` prints the same machine-wide `/sms` URL with no doubled slash and no ingress. The pure rewrite is unit-tested in `workspace::registry::upgrade`. |
| `tests/workspace_access_policy.rs` + `tests/access_boundary.rs` + `tests/agent_access_adapter.rs` + `tui::app_brain::tests` | Portable mode ownership/defaults, strict and atomic persistence, exact advisory contract, real App launch-context parity, adapter mechanisms, option-terminated prompt argv, selected cwd, honest typed status, naive warning limits, and minimal environment. |
| `tests/pi_acceptance.rs` + `tests/fixtures/pi/fake_pi.sh` | The facade driving a real fake pi process: the argv pi receives (declined project trust, Brain's extension by path, Brain's session id, and an option-looking prompt kept as one argument after `--`), the exact terminal bytes for typing, submitting, a busy-turn follow-up, and a new session, the Brain identity environment, and no inherited provider secret. |
| `tests/pi_extension.rs` + `tests/fixtures/pi/extension_harness.js` | The real pi bridge under Bun/Node with a stand-in ExtensionAPI: registered events, `session_start` reason as bridge source, an ephemeral session with no id, last-assistant selection, error and abort suppression, settle-once publication, marker-only receiver authority with a minted turn id bounding its tool events, stdin-only payloads with a minimal environment, a clean no-op without `BRAIN_ROOT`, and one artifact through the real Python bridges and state database. |
| `agent::pi::probe` tests + `tests/fixtures/pi/fake_pi.sh` | A stand-in `pi` answering the three read-only probe questions, so no test depends on the developer's own pi install, configuration, or provider credentials: version floor (below, exactly at, newer, pre-release, and output from some other program), a `--help` listing missing one flag Brain appends, an unreadable model catalog, an empty one, and a healthy install. `agent::pi::sessions` tests cover pi's working-directory encoding, both directory overrides, and exact session-file matching. |
| `tests/startup_migration/pi_frontend.rs` | A pre-pi database gains the widened `agent_kind` contract by being opened, then accepts a pi row; a downgrade restores the previous contract, drops only the pi rows, and rebuilds the one-main index the table rebuild removed. |
| `tests/startup_migration/opencode_removal.rs` + `state::retired_frontend::tests` | Upgrading to 0.124.0 removes every OpenCode file Brain installed, keeps edited, unrelated and symlinked ones without blocking startup, clears the env values and names what launches now, and archives saved sessions while conversations keep their transcripts. A downgrade restores the exact 0.123.1 files, links, env values, contracts and rows, and never overwrites a choice made since. |
| `tests/startup_migration/live_ownership.rs` + `tests/live_updates/upgrade.rs` | Isolated two-workspace upgrades from the historical epoch 4, exact hook rollback, permissions and repeated repair. Live locks defer migration while the installer publishes the binary and prevent direct incompatible handoffs. The recovery test checks guard-only stop requests and keeps full release addresses out of logs. The `live_ownership/` cases exercise read-only and inaccessible live locks, direct rollback with a pending marker, a separate XDG registry with an inaccessible note, missing or duplicate witness keys, positional arrays, protected refusals with a missing lock, later unwritable destinations and the OpenCode boundary. macOS cases set real immutable and append-only flags on hooks, the stamp, the witness, the database and guard files. The macOS inheritance cases set real ACLs in disposable fixtures, covering the stamp, witness, SQLite journal, second workspace settings, missing directories, limited inheritance, applicable users and groups, explicit grants, no-op files and retries without temporary files. Guard fixtures hold a disposable lock and observe stop requests without running an agent. They cover inherited restrictions on new stop files, read-only databases with and without rows, and rollback journals with denied writes or a second link. Held SQLite readers and writers block downgrade before a stop request. After release, the fixture can take an exclusive transaction while Brain waits for the guard. Unit tests change the guard, launch or record during preflight and the witness or record ID after the exclusive check. The ACL cases distinguish parent and source delete rights, test directory aliases, metadata and reopen failures, and keep file creation independent of subdirectory creation. Startup tests retry an explicit unfinished note with an absent or empty database and preserve ambiguous evidence. A refused handoff preserves both roots and recovery evidence. Exact targets need no replacement and ordinary stamps remain best effort. Interrupted and patch upgrades exercise missing settings and wrong modes with current scripts. `linked_roots.rs` compares inode, mode, time and content of a whole workspace behind a symlink: it stays usable and untouched with exact files, does not stop the repair of another workspace, and is refused before any write when a script, a mode, a setting, a repeated entry, a lock file, an older script name, `capture/` or a whole managed directory needs repair. Unsafe hooks and roots, damaged locks, lost records, corrupt SQLite and orphaned claims or launches without declared foreign keys block unsafe changes. |
| `tests/startup_migration/capture_directory.rs` | Upgrading to 0.94.0 gives **every** registered workspace root a `capture/` in-basket; reconciling the current version restores one that was deleted; a downgrade removes an empty in-basket but leaves a filled one (and its file) untouched, because a rollback must never trade the user's captured material for a tidy listing. |
| `tests/workspace_runtime_isolation.rs` + `tests/workspace_runtime_isolation/` | Two-workspace portable-store, env-identity, default-change, state, lock, response, and sync-runtime isolation, split by concern with shared fixture support. |
| `tests/sync_workspace_paths.rs` | Direct UUID separation for sync paths, concurrent cross-workspace locks, same-workspace serialization, journal reads, and current-state reads. |
| `tests/sync_workspace_identity.rs` | Pure and compiled-binary remote manifest identity decisions, fail-closed mutation ordering across sync/repair/check, two-record cross-adoption refusal, absence of UUID workdir creation before identity, active-migration refusal before rclone, and gated real-rclone setup claim/publication/read-back. Unit barriers additionally prove two-phase late-claim election remains safe with a non-atomic canonical-copy fake. |
| `tests/sync_trigger_workspace.rs` | Legacy engine and the shared detached-runner recipe. Exact detached canonical argv plus expected workspace UUID, compiled bootstrap mismatch refusal, injected child launch, concurrent cross-workspace lock entry, and same-workspace coalescing/following with bounded channels. |
| `tests/sync_engine.rs` + `tests/sync_engine/` | The v2 sync engine through the binary on two Macs sharing a local remote: commands, conflicts, protection, setup, task hints, R1 to R4 with controls, nothing waiting on a held transfer, and runner crashes (see "The sync engine through the binary" below). |
| `tests/sync_local.rs` + `tests/sync_local/` | Legacy engine. Gated real-rclone harness with focused transport, CSV merge, conflict, schema-transition, and multi-workspace modules; two concurrent local remotes use distinct production UUID-derived workdirs and CSV baselines, a mismatched remote manifest refuses before bisync, a wrong-typed present task schema refuses without publication, and a configured second legacy machine joins an already-current remote through the real coordinator, floors stale task/habit counters, allocates non-colliding IDs through the real mutators, then converges both machines and remote byte-for-byte. |
| `tests/sync_never_blocks.rs` | Source guard: no code outside `src/sync/` takes, tests or waits on the legacy sync lock, except the listed legacy call sites that ask `sync::v2::quiet` first. The runner's election lock stays inside `src/sync/`. |
| `tests/watch_local.rs` | Real watcher callbacks over temporary personal and family roots; dropping one joined worker leaves the peer live, with channel deadlines instead of sleeps. |
| `tests/multi_workspace_acceptance.rs` + `tests/multi_workspace_acceptance/` | One hermetic personal-plus-family scenario covering selector/default policy, UUID caches and locks, one shared server, authenticated wife assignment through the real task script, deterministic display-ID reconciliation, disabled family triage, registered-frontend advisory capability parity, family unavailability, personal continuity, and final server shutdown. |
| `tests/workspace_docs.rs` | Stable clap-to-doc workspace commands, selector spellings, storage locations, obsolete root-write rejection, and honest access-language invariants. |
| `agent::codex::sessions` + `agent::codex::frontend_tests` | Codex resume validation against a temporary rollout tree: an exact trailing-segment id match, refusal of prefix collisions and of ids not following a `-`, unrelated filenames, a missing sessions directory, day-tree search including older days, and no descent past the day level. The frontend half proves the interactive and response-channel predicates agree, that no resolvable home means nothing is resumable, and that a validated id becomes `codex resume '<id>'`. |
| `tui::app_brain::tests::receiver_durable_reconstruction_matrix` + `receiver_recovery_frontend_matrix` | Composed fresh-App restart proofs for queued, claimed, launching, launched, accepted, processing, recovery, cleanup-gated response, answer-ready, delivering, retrying, acknowledged, failed, and done. The orderly matrix directly invokes receiver-runtime and generic controller shutdown on every originating App and asserts the immediate durable outcome before reconstruction. A separate crash matrix preserves drop-only coverage. Every row proves database-authorized resumption or explicit terminalization and advances a later FIFO job. Retained transport and delivery recorders directly exclude original inbound replay, terminal agent relaunch, and acknowledged provider replay while proving the intended recovery and due-delivery attempts. Recovery repeats reconstruction through `AgentController` for Claude, Codex, OpenCode, and pi while retaining the exact native session. |
| `tui::app_brain::tests::{receiver_durable_launch,receiver_durable_lifecycle,receiver_durable_binding_completion,receiver_durable_resume_boundaries,receiver_durable_resume_completion,receiver_durable_shutdown,receiver_durable_attachment_worker}` | Composed production-tick coverage for disabled/busy gating, freshness-first exact renewal, timestamp/job-ID FIFO, an arrival waiting unclaimed behind an active run, isolated all-frontend controller launch, exact artifact correlation, atomic native-binding plus terminal evidence commit, exact-session removal after controller validation, expiry and owner replacement after terminal validation, resumed Codex second-run completion when the durable binding already equals the lifecycle-native session, post-validation owner renewal for missing all-frontend history and resume-probe errors, post-registration owner renewal for a rejected exact resume claim, live-owner Fresh controls for each fallback, retained planning retry after binding mismatch or SQLite error, barrier-driven lifecycle rotation after validation that preserves the old artifact and active run, successful-spawn owner loss/allocation failure/launch-commit failure fencing, lost ownership without job/retry mutation, progressed stale-state refusal, synchronous spawn retry and post-spawn child-exit fencing, receiver-first claimed/active shutdown, attachment process cancellation and owning cleanup, reply/task/sync terminal effects, and unchanged view, tab, visibility, and focus at launch, close, and next launch. Tests use injected clocks and event barriers rather than fixed sleeps. The resume-error cases inject one probe failure at the validation boundary and require a retry there instead of a fresh session. An unavailable-command control requires a planning retry before that boundary; real compatibility/deadline tests remain separate. |
| `workspace::templates` tests | The seeded `AGENTS.md`: written when absent, never overwriting an edited copy, idempotent, describing every top-level directory itself (so it needs no companion document, and links none), carrying nothing instance-specific (no `~/brain`, absolute paths, private skills directory, or personal names), and naming only skills Brain actually bundles — checked in passages that discuss skills, so an example project slug is not mistaken for one. Seeding writes **no** `README.md`, and an existing one is left untouched. |
| `tests/empty_workspace_initialization.rs` | First-run scaffolding through the compiled binary: an empty workspace still counts as empty after automatic lifecycle installation, then gets PARA + CSVs + counters + a schema document declaring v2/`task_uuid`; a sync subcommand seeds the document it needs (sync dispatches before the workspace gate); and **a first sync that fails still leaves the whole task store in place**, since seeding it afterwards left a joining machine merging as `Legacy` against a `Current` remote with an empty `tasks/`. |
| `sync::csv_merge::remote_csvs` + `sync::csv_sync::tests_sections::remote_schema_publication` + `sync::setup` schema_preflight | Remote task-schema generation decided by CSV *content*: absent/current/legacy classification (header-only current CSVs are current, whitespace proves nothing, one legacy CSV makes the remote legacy), a remote missing only its schema document is healed by publishing it, a failed publication is surfaced rather than assumed healed, and genuinely legacy remote rows still refuse while naming `brain workspace migrate`. Setup's guard refuses on legacy rows instead of on mere CSV existence. |
| `sync::identity::adopt` tests + `tests/sync_local/manifest_adoption.rs` | A machine joining an already-synced workspace: the remote manifest is adopted with its `receiver_ingress_id` preserved (minting would fork it, and bisync never reconciles the manifest), a remote owned by another workspace UUID is refused without writing, malformed remote bytes are refused, an existing local manifest is never replaced, and an empty remote leaves the registry UUID as the fallback. The unit half uses a fake remote with B2's blank-read semantics; the `sync_local` half drives real `rclone` against a local-path remote. |
| `tasks::schema::seed` tests | The embedded canonical `tasks/SCHEMA.json`: it declares schema version 2 / `task_uuid` merge key / mutable `task_id` display identity, its documented columns equal the headers Brain seeds and are all known current columns (the drift that left the pre-existing document declaring `assignee`), it carries no personal data, and seeding is write-only-when-absent, idempotent, a no-op without a `tasks/` directory, and leaves a freshly seeded workspace reading as schema-current. |
| `tests/workspace_requirements/task_schema.rs` | The `TaskSchema` health row: `incomplete` without `tasks/SCHEMA.json`, `ready` with it, so `sync status` cannot report a workspace ready when its next sync must fail. |
| `tests/workspace_suggestion_selector.rs` | Source guard: every backticked `brain <command>` a production message suggests for a workspace-scoped family (`sync`, `config`, `persona`, `tasks`, `habits`, `todo`, `reindex`, `user`) must carry `-w`/`--workspace`, so it goes through `workspace::suggest` rather than a hand-rolled literal. Machine-local and registry-level families (`env`, `skills`, `server`, `workspace`), `--help` examples under `src/cli/`, inline test modules, and the two rename-notice literals that *name* a command are excluded on purpose. |
| `tests/phase2_acceptance.rs` | Hermetic composed acceptance fixtures for one portable person selected from two independent machine registries and authenticated inbound identity flowing through `ActorContext` into a real task-script assignment. |
| `tests/todo_script_mutators.rs` | Brain-owned task scripts, including selected-root `BRAIN_ROOT` propagation and isolated actor/workspace environment for every subprocess. |
| `tests/task_schema_migration.rs` + `tasks::schema::transaction_tests` | Temp-only coordinator-owned migration primitives: workspace/kind-scoped deterministic UUIDv5, duplicate pre-existing UUID repair across task and habit CSVs, explicit last-legacy-sync and pre-existing durable-backup-base preconditions, exact durable portable backups, canonical/lexical backup-path separation, strict current-schema detection, row/display-ID preservation, byte-idempotent reruns, injected deep-directory and backup-file parent open/sync failures, descriptor-relative backup publication after parent replacement, immediate journal-temporary cleanup, and crash/failure recovery before and throughout replacement. Ordinary startup and sync never call this activation path. |
| `tests/multi_workspace_migration.rs` + `tests/multi_workspace_migration/` | Exact rollout ordering and state classification, activation locking before discovery and journal creation, UUID-scoped journal resumption, replayable local-only legacy-to-current joining with task/habit counter max/floors under stale, malformed, and missing inputs, duplicate-UUID repair during resumed verification with current CSV/baseline republish, schema-last CSV/baseline/metadata publication with injected transport failure, resume-only recovery across ambiguous publication, post-final-sync config/user/assignment reload, injected atomic journal/backup failures, privacy-limited backup inventory with nested-symlink refusal, canonical `assigned_to` sender/assignment gates with shipped headless remediation, and a compiled-binary local rollout proving preflight no-write refusal, complete cutover, retained backup, and byte-idempotent rerun. |
| `tests/task_id_collision_merge.rs` + `sync::csv_merge`/`csv_sync`/`counters` tests | Temp-only and pure fixtures for UUID merge identity, full canonical known-field headers, deterministic forward-compatible fields, remote schema absence/newer/malformed/mismatch refusal, deterministic display-ID collision winners/allocation, mirror-order and repeat convergence, pipe/comma `blocked_by`, production-format free-text `see_also` rewrites with URL and substring preservation, deleted-target fallback without marker leaks, project metadata reverse links, retry and local/remote error classification, strict/forward-compatible whole-operation schema policy, no-write refusal, and task/habit next-counter floors. |
| `tests/triage_habits_config.rs` + `tasks::triage_habits` tests | Temp-only managed-definition reconciliation, rename-stable marker identity, CLI/TUI/web mutation guards, strict malformed-config refusal, managed-only and unmanaged-carrier display-reference purge, authenticated workspace-bound journal recovery, interprocess ownership, transaction module-size guards, live-file continuity, fresh re-enable, startup/reindex/repair restoration, suppressed-alert post-sync refresh, palette-enable/startup-refresh interleaving, and injected crashes at internal publication and cleanup boundaries. |
| `skills/todo/scripts/tests/test_workspace_context.py` | Standalone Python subprocess coverage for selected-root-only writes, effective-actor assignment, explicit portable-membership validation, legacy and absent assignment-header migration, empty-CSV schema initialization, missing-context failure, UUIDv4 creation, UUID-preserving edits, fresh habit-occurrence identity with assignment/system-key retention, feature-gated managed triage completion, stale-snapshot refusal for CSV and project metadata, shared-owner serialization, protected removal, concurrent counter allocation, and managed-history garbage collection. |
| `tests/verbose_cli.rs` | End-to-end `--verbose` contract for the compiled binary: stdout mirroring, `~/.cache/brain/logs/` log-file creation (role-bearing `__cli__` name), command/action breadcrumbs, and task CSV load/write logging. |
| `tests/logging_notification_reentrancy.rs` | Re-entrant session-change notification across rotation (512-byte threshold) in its own integration binary, isolated from `--lib` unit tests and `tests/logging_core.rs` so the process-global `LOGGER` stays clean. |
| `tests/logging_core.rs` | Core logging in `src/logging/`: filename build/parse round-trips (roles, `__r<part>` rotation, daily hook name, slug sanitization, unparseable fallback), injected-threshold rotation with multi-file session history, atomic `bind_workspace` rename, write-error and poison recovery, panic-hook and fatal-exit capture, 10-day plus 500 MiB retention (symlink safety, active-file protection, 6-hour throttle), `server.log` rotation, PID-verified sidecar read/write (live PID trusted, dead PID `None`), and single-line error-chain formatting. |
| `tests/clipboard.rs` | Pure clipboard classifier (`select_clipboard_backend`) across local macOS, `SSH_CONNECTION`, `SSH_TTY`, tmux with `allow-passthrough=on`/`all`, `set-clipboard=on`/`external`, both `off`, probe-unavailable, and `TERM=dumb`; exact OSC 52 direct and tmux DCS passthrough bytes; 74,000-byte OSC 52 limit and honest failure reporting. |
| `tests/log_cli.rs` | `brain logs` CLI parity through the compiled binary: `path` over PID-verified `active-logs.json` / `server/active-log.json` / `sync-v2/active-log.json` with finished-log fallback, `--all`, `--role`, `--copy`, `--json`; `list` (alias `ls`) and `search` filtering by date/time/role/workspace/filename with `--days`, `--limit`, `--json`, clean stdout, and exit 1 on no matches; side-effect-free `--help` for every form. |
| `tests/log_export.rs` | Bounded recent-log export (`logging::export::recent_logs`): newest 2,000 lines / 256 KiB with version, source path, and omission notice, chronological order, and large-line bounding. |
| `tests/log_export_process.rs` | `brain logs [FILE] [--copy]` and `brain logs open` through the compiled binary with isolated `HOME` and fake opener/clipboard tools: backwards-compatible open and copy behavior, local `pbcopy` contract, and error reporting without a ready workspace. |
| `tests/receiver_diagnostics.rs` | End-to-end proof that the three recurring receiver bugs are diagnosable from logs alone (webhook framing/route/signature-reason/dedup/artifact/provider diagnostics, edge-triggered pending without tick flood, deduplicated blocked-queue and server shutdown/shutdown-cause logging) with no private canary in any log, stdout, or stderr. |
| `tests/agent_and_tui_logging.rs` | `AgentController`, command-probe, `PtyPane`, skill-signal, and TUI sidecar diagnostics: launch/shutdown/rollback causes, probe timing and exit codes without configured command strings, PTY spawn/exit facts without env values, malformed skill signals, and `active-logs.json` publish/update/remove with non-blocking retention scheduling. |
| `tests/sync_and_migration_logging.rs` | Sync and migration diagnostics: `brain-sync` sink wiring, runner `sync-v2/active-log.json` publish/remove, legacy v1 child exit and CSV sync failure logging, startup-migration version/step logging into the run log, and `install.sh` owner-only installer logs with side-effect-free `--help` and invalid arguments. |
| `crates/brain-sync/tests/log_sink.rs` | Engine `LogSink` unit coverage: runner lifecycle and pass lines reach an installed sink, the no-op sink stays silent, election retries log, and an oversized `rcd.log` rotates before spawning. |
| `tests/search_cli.rs` + `search::` and `command::search` tests | Word-on-one-line and whole-path matching, path-only hits only when no line matches, excerpt cutting, the walk's dotted-name, text-type, and size skips, bucket-then-path-then-line order with `archive/` last, limit truncation that keeps the total, the exact JSON contract, the no-terms prompt decision, the narration line, the themed rows with control characters stripped, and through the compiled binary the JSON, narrowed, limited, refused, and human forms. |
| `tests/stats_cli.rs` + `stats::` and `command::stats` tests | Each task and habit count against the views' own selector, filter, and default visibility; bounded note and in-basket walks that skip dotted names and stop at their limit; the exact JSON contract; a load that writes nothing; the themed summary; and through the compiled binary a workspace built with `brain` commands plus invented notes. |
| `tests/project_list_cli.rs` + `project::{scan,list}` and `command::project` tests | The tolerant record read (a missing `due` reads `none`, an unreadable file is reported, dotted names and folders without a record are skipped), active-before-archived order, `--status` validation and narrowing with counts that describe the listed rows, the exact JSON contract, the aligned table, and through the compiled binary the active, archived, filtered, refused, and human forms. |
| `tests/due_phrase_cli.rs` + `tasks::due_phrase`, `tasks::add`, `tasks::set`, and `tasks::mutate::tests::defer` tests | One due-date grammar: every accepted form against a fixed Friday, refusal that lists the accepted forms, the selector's weekday rule shared rather than copied, `add` storing the resolved date (the `--due tomorrow` regression) and refusing an unreadable phrase before any write, `set` and `defer` resolving phrases while `+Nd` keeps counting from the row's due date, and the `due` fields of `add --json` and `set --json`. Through the compiled binary, `add`, `set`, and `defer` store the day a phrase names. |
| `ownership::{decision_tests,process_tests}` + `startup_migration::live::tests` | Pure ownership decision tables (`tui_life`, `agent_life`, `claim_decision`, `release_decision`, and `claimable`, including same-second PID reuse and placeholder rejection), live-lock checks (`LiveGuard::lock_name` and `lock_held` for held, unlocked, removed, symlinked, and escaping names), and real-process probe tests (`SystemProbe` start times, rejection of non-zero `ps` start-time output, process groups, leader-gone groups with surviving children, invalid IDs, and `boot_id`). The process tests spawn real child groups via `ownership::test_agent::Agent` and terminate their own process groups at most once across explicit `end()` and `Drop`. |
| `ownership::guard::tests` + `tests/agent_guard.rs` + `pty_pane::tests::a_launch_with_a_guard_starts_the_agent_below_it` + `command::server::killall::tests::an_agents_guard_is_neither_a_server_nor_a_tui` | Guard file locking, repeated stop requests, lost-directory non-recreation, `0700`/`0600` owner-only permissions, invalid nonces, symlink/hardlink refusal, `run_if_asked` argument gating, `PtyPane` guarded command assembly (holding the fake guard on a release file until `child_pid` is read), and `killall` exclusion of guard commands. `tests/agent_guard.rs` runs the real `brain __agent-guard` binary in a real PTY while the test plays the TUI by holding a real `LiveGuard` (dropping that live lock is how the TUI ends), covering natural exit code propagation, live-TUI group `SIGHUP`, dead-TUI hangup, staged stop on request (including HUP-ignoring, HUP+TERM-ignoring, and surviving-child cases) never firing under a live TUI, keeping `<nonce>.lock` held and allowing contention-free `scan_live_instances` reaping when a dead TUI's lock file is re-locked exclusively while a descendant survives, refusal (`125`) when the TUI is already gone (including when the PTY master or stderr pipe is already closed), and `GroupEvidence::Present { leader: Observed::Missing }` after a `SIGKILL`ed guard; each test waits until its process group is empty and cleans up in `Drop`. |
| `ownership::{race_tests,test_support}` | Real-process, real-SQLite, and real-lock claiming, lease lifecycle, and recovery coverage: competing TUI races, stopping a dead TUI's guarded leftover agent without disturbing bystanders, crash-point preservation (pre-spawn claim clearing, unrecorded spawning and surviving-child protection), closed Main reservation and same-TUI transfer, asynchronous start-time recording, damaged and mid-sweep/pre-claim lost-record fail-closed handling, guard command assembly, unclaimable placeholder filtering, and `ended_pid` reaping a plain `/bin/sh -c "exit 0"` child without wrapping `Agent` or sending any signal. |
| `tests/ownership_processes.rs` | Separate TUI processes on one ownership record, and the real `brain server` commands beside them. See [Live ownership tests](#live-ownership-tests). |
| `ownership::{rotation_tests,stop_boundary_tests,evidence_tests,service_tests,release_tests,lost_record_tests}` | Task 5 upkeep and manual-release coverage. Simulated probes plus real temporary SQLite/lock files reproduce foreign-TUI settlement, receipts stale before or during reads, repeated binding intents, snapshot-before-reader ordering, record deletion/replacement at the final TUI probe across every stop caller, changed launch revisions, and process-group changes during member listing. No process is signaled by the new race fixtures. Diagnostic tests preserve retry after fresh stopped proof and forbid termination advice for unverified processes. |
| `command::server::release::tests` + `tui::app_ownership::clear` + `manual_session::clear_stuck` | Clearing a stuck session: the exact list, commands and exit codes with and without a terminal, `--yes` that never overrides a refusal, the palette's search, choice, `Esc`, refusal banner, lost record, open-window and key-pressed-meanwhile cases, rows at 80 columns with long names and IDs that share a start, a terminal that cannot be asked, no stop when the chosen row did not say so, and no tab title in the log. `brain killall` itself is never run, because it stops every Brain server on the computer: `command::server::killall::clear_tests` runs its last step, `clear_conversations`, on a temporary home: nothing stuck, all cleared, some left, a TUI that ends between the two looks, and a lost record. |

Task 6 adds focused controller ownership tests under
`agent::controller::tests::ownership`: claim-before-spawn, guard handoff and PID,
competing workspaces, unused preparation, Main reservation/reopen, missing roles,
all three frontends' known-ID rules, uncertain/partial spawn custody, duplicate
spawn refusal, bundle cleanup retry, transient record release retry, lost-record
shutdown, and controller reuse. Failed Main regressions cover deferred bundle
cleanup, busy record release, and partial spawns with unconfirmed group exit;
successful Main reservation remains covered separately. They use temporary
homes and fixture children. `agent::controller::tests::replacement` exercises
the normal unowned controller launch path with a real PTY, preserving the
existing child, private bundle, and exclusive owner lock on reuse refusal.
It also covers surviving descendants and reuse after a drained group.
`agent::controller::tests::reuse` runs configured Claude, Codex, and pi controllers
with real PTYs and controlled failures after their second spawn. It verifies that
a previous successful shutdown cannot skip the caller's first cleanup, that a
failed caller cleanup remains retryable, and that readiness refusal does not
reopen completed cleanup. Each fixture ends its own PTY group on test failure.
`preparation::binding_tests::ownership` verifies failed Main cleanup after a
post-spawn executable recheck rejects the launch and shutdown must be retried.
The existing `tui::app_brain::tests::receiver_retention::d64_ownership` cases
also guard the neutral unowned path: ordinary and recovery spawn failures keep
their exact registrations and durable cleanup after the caller's first failed
shutdown, then terminalize once a later retry succeeds on both email and SMS.
`pty_pane::observer_failure_tests` injects observer-attach failure around a real
PTY child, verifies unreaped group custody and shutdown retry, and proves that a
reap error after group drain retains no signal target. The focused agent, PTY,
and registry boundary suites cover this internal wiring before TUI activation.

`tui::app_brain::tests::ownership_spawn_responsiveness` holds a real SQLite
writer or the shared record mutex while Main and Additional launch. Task-search
keys still run. Synthetic transports exercise cancellation before and during
entry, unread success, panic, failed shutdown, interrupted handoff and ordered
quit across Claude, Codex and pi. Temporary workspace and machine records cover
identity changes, neighboring tab compaction, and exact Main reservation
rotation through checked quit. These tests never start a provider.

Task 6 whole-review regressions add `ownership::{grant_barrier,prepared_cleanup,privacy}`
under the controller tests: real grant locks pause spawn while the ownership
record or launch changes; real SQLite writers delay discarded and failed
preparation cleanup; retries preserve advanced, foreign, and replacement rows.
The pending manual error path checks private user detail against captured logs.
`receiver_retention::owned_spawn` installs ownership only in test preparations
and exercises ordinary/recovery Email/SMS retention, later cleanup, one durable
unavailable notice, and FIFO blocking. D64 continues to cover unowned callers.

`ownership::spawning_tests` schedules real SQLite contention immediately after
`Spawning` publication and before post-commit record checks. It verifies full
snapshot custody after an intervening title change, refused final spawn,
deferred cleanup, and same-conversation retry. File-move fixtures cover return
before lease drop and after queued cleanup has encountered a missing file or
a replacement, whose bytes remain unchanged. These boundaries use one-shot
test-only callbacks and zero SQLite busy timeouts, without timing races or
process signals. A controller regression keeps completed shutdown independent
of lost-record retry custody and verifies cleanup when the original returns.

### Phase 2 migration and convergence matrix

Every row below uses temporary roots, registries, caches, databases, and CSVs.
No test reads or writes a real user workspace.

| Scenario | Evidence |
| --- | --- |
| The same portable person is selected on two simulated machines | `two_machine_registries_select_the_same_portable_person` attaches the same portable workspace from two isolated machine registries and selects the same portable user ID on both. No device-specific identity is generated. |
| Authenticated inbound identity drives default assignment | `authenticated_inbound_actor_drives_default_task_assignment` maps generic email and phone senders to a second workspace member, proves that identity overrides the local user, exports the immutable actor context, and creates real task rows assigned to the inbound actor. |
| Two machines independently create the same display ID | `tests/task_id_collision_merge.rs` gives distinct UUID rows the same display ID, swaps local/remote order, and repeats the merge to prove deterministic convergence. |
| Relationships survive display-ID reconciliation | `tests/task_id_collision_merge.rs` covers composite `blocked_by`, bounded free-text `see_also`, deleted-target fallback, and project metadata reverse links. |
| Legacy rows receive stable migration identity | `tests/task_schema_migration.rs` derives UUIDv5 from workspace UUID, CSV kind, and legacy display ID. `tests/multi_workspace_migration/` then drives the compiled explicit command through a complete local cutover and byte-idempotent rerun with one retained backup. |
| Concurrent empty-remote setup elects one owner | `sync::identity::tests::late_competing_claims_stage_then_only_one_retry_publishes_with_non_atomic_copy` uses barriers and a deliberately non-atomic canonical-copy fake, with no sleep, to prove that newly staged claims never publish and only the durable lowest UUID wins on retry. |
| Schema transition survives the legacy/current boundary | `tests/multi_workspace_migration/schema_transition.rs` proves remote compatibility preflight, CSVs, durable baselines, then schema ordering and retryable failure. `tests/sync_local/schema_transition.rs` uses real rclone for final legacy sync, migration, immediate current sync, a second legacy-machine join, and an independently current unconfigured machine establishing an empty remote before a second current machine converges. |
| Disable purges managed history without false-positive loss | `tests/triage_habits_config.rs` removes managed definitions, open rows, completed history, and derived references while preserving same-named unmarked rows and unrelated transcripts. `tasks::triage_habits::purge` limits JSON edits to top-level `tasks[]`, preserves unrelated JSON/text bytes and ambiguous display references, and aborts on malformed JSON, invalid UTF-8, or traversal failures. |
| Re-enable starts fresh | `disabling_purges_every_managed_row_and_derived_reference_then_reenables_fresh` proves exactly two new open managed rows, new UUIDs, and no restored history. |

The suite does not claim a filesystem sandbox, a general prompt-injection
detector, live cloud migration against a production remote, or live provider
compatibility beyond the probed version and flag contracts. Shared HTTP receiver routing and exact durable
TUI consumption are covered by the active Phase 4 integration suites.

### Phase 5 composed acceptance matrix

The Phase 5 scenario uses one temporary machine registry and two roots. The
omitted selector resolves personal while `-b fam` resolves family; the roots
have different UUID caches, TUI locks, sync locks, and live leases in one
shared process. A signed family SMS resolves the portable wife identity and a
fake agent transport invokes the real Brain-owned task script with that actor,
producing a wife-assigned row. The same run proves deterministic display-ID
collision repair, no managed triage state when family triage is disabled,
equivalent registered-frontend advisory launches without personal capability
material, family unavailability after its fake TUI closes, personal receiver
continuity, and shared-process exit after the final close.

`tests/sync_local.rs` supplies the gated transport complement when `rclone` is
installed: both workspaces resync concurrently through their production
`WorkspacePaths`, maintain separate workdirs and CSV baselines, and reject a
remote UUID mismatch before any bisync workdir or remote content mutation.

### The sync engine: crate, simulation and harnesses

The engine's tests live in `crates/brain-sync`. They run without building Brain
(`cargo test -p brain-sync`), and the commands for each file are in
[sync-engine.md](sync-engine.md#running-the-tests). Each integration file under
`crates/brain-sync/tests/` covers one concern:

| Concern | Files | What they pin |
| --- | --- | --- |
| Registers and convergence | `converge`, `conflicts`, `tables`, `table_rows`, `table_columns`, `table_safety`, `table_pumps` | Every delivery order reaches the same winner. Conflicts list the losers, and restore and dismiss record the right revision. Table rows and fields follow the row rule. |
| Capture and publish | `capture`, `segments`, `pipeline`, `staging`, `transfers`, `transfer_jobs`, `exchange`, `deferred` | Stat-gated capture, segment cut points, the publish order, the guarded exchange, and transfers as daemon jobs with small and large slots. |
| Deletes and guards | `delete_guard`, `preview` | The delete guard holds back more than ten entities and more than the configured percent, and `brain check` previews the same decisions without writing. |
| Catching up | `catch_up`, `catch_up_failures`, `catch_up_polls` | A lagging stream is caught up beside the discover cycle (M7.5, M7.6): no step waits for its listing, its window and slices bound memory and cycle length, the listing slot is taken in turns, failures and unreadable logs are reported once and wait longer each time, a pass settles offline, and polls keep their cadence during a catch-up. |
| Crash recovery | `recovery`, `recovered_applied`, `publish_recovery`, `discover_failure` | A killed pass resumes from its journals, and a failed discover leaves the other streams alone. |
| Genesis, join and repair | `genesis`, `genesis_checks`, `join`, `join_base`, `join_report`, `repair` | The migration's modes, the join's per-file outcomes, and the repair report. |
| Runner and requests | `runner`, `runner_rows`, `runner_process`, `scheduler`, `leases`, `status` | Request rows and their outcomes, the election lock, the scheduler's timing, editor leases, and the status model. `runner_process` kills and stops a real runner process. It needs `rclone` and `python3`. |
| Remote contract | `remote_contract`, `daemon_local`, `smoke` | The `Remote` trait's contract, pinned for the in-memory remote and the real daemon on a local directory. |
| Simulation | `simulation` | A seeded model of several replicas with random delivery, failures and restarts, checked against the reference reducer. |
| Scale | `scale` | The 4 GB and 100,000-file budgets of design section 7. |

**Simulation.** `simulation` checks the causal model with random histories. Its
soak runs seeds 1 to 5,000 and is opt-in. A failing seed replays alone with
`SIM_SEED=<n>`, so a failure is always reproducible from its number.

**Opt-in harnesses.** None of these runs by default. Each one names what it
needs, and each skips with a note when that is missing.

| Harness | Needs | Notes |
| --- | --- | --- |
| Real B2 (`crates/brain-sync/tests/b2.rs`, and the performance budgets in `tests/sync_engine/b2.rs`) | Three values in the worktree's `.env`: `BRAIN_DEV_B2_BUCKET`, `BRAIN_DEV_B2_KEY_ID` and `BRAIN_DEV_B2_APP_KEY`, for a nonproduction bucket | Each run writes only under `sync-engine-tests/<run uuid>/` and purges that prefix when it ends, also when an assertion fails. The panic hook redacts the credentials from every message. |
| Scale (`crates/brain-sync/tests/scale.rs`) | `rclone`, and 8 GB free for the 4 GB tests | Run one at a time, with `--test-threads 1`. |
| Migration rehearsal (`tests/sync_engine/rehearsal.rs`) | `rclone`, APFS for the copy-on-write clones, and `BRAIN_REHEARSAL_ROOT` set to a workspace root | The real workspace is only read, through `cp -cR` clones. `BRAIN_REHEARSAL_SCRATCH` names the scratch directory when the default is on another volume. `BRAIN_REHEARSAL_LIMIT_MINUTES` caps the run. `RCLONE_LOCAL_NO_CLONE` must not be set. |
| Synthetic rehearsal root (`BRAIN_REHEARSAL_GENERATE`) | A new or empty directory | Writes a made-up workspace for the rehearsal to read. It holds no real data. |

Every harness runs with `HOME` and `XDG_CONFIG_HOME` set to a scratch
directory, as every manual run does. The owner's real workspace is read only by
the rehearsal, and it is never uploaded.

### The sync engine through the binary


`tests/sync_engine.rs` runs the real `brain` binary against the v2 sync
engine. Each submodule under `tests/sync_engine/` is one concern: the sync
commands, conflicts, protection, setup and task hints of M5.1 to M5.9, and
the system tests of M5.10: `r_cases` (R1 to R4 and their three controls, each
ending with both Macs' trees equal), `never_blocks` (the flows of design 4.12
with a transfer or genesis in flight) and `crash` (a runner killed mid-install
and mid-upload). Every test skips with `skipping: rclone not on PATH` when
`rclone` is missing. `fresh_join.rs` and `fresh_join_startup.rs` join a new
Mac with an empty root to a store a genesis built and compare its tree with
the first Mac's by content (M6.7a to M6.7d, M7.0), verifying that neither
`AGENTS.md` nor the agent lifecycle files are written before first contact,
customized copies installed from the store survive with no conflict, and
missing lifecycle files are regenerated once contact completes.

- **The world.** `support::World` is one temporary directory holding a
  remote directory and a shim directory. `World::mac(name)` adds a Mac with
  its own `HOME`, `XDG_CONFIG_HOME` and workspace root, a registry whose
  `sync` block is bound to protocol 2, a workspace manifest, one user with a
  persona and an empty task store. Every scenario uses two Macs of one world
  and waits only through the binary, the file system and
  `brain_sync::client::status`, with liveness limits of at least 30 s.
  Dropping the world stops every runner. At most six worlds run at once
  (`load::Turn`): each runs debug `brain` processes, runners and rclone
  daemons, and a TUI's shared server must come up within 2 s, so one world
  per test thread would load the machine far past a person's Mac.
- **The alias shim.** An `rclone` script first on `PATH` turns the `BRAIN`
  remote into an alias for the remote directory and turns cloning off, then
  runs the real `rclone` (`REAL_RCLONE`). Production code has no test hook,
  and runners and their daemons inherit the shim through the environment.
- **A held transfer.** `held::hold_upload` writes a 32 MiB file and starts the
  Mac's runner with `RCLONE_BWLIMIT=256k` through `brain sync --if-idle`, then
  waits until the status shows that upload. It needs about two minutes, so
  `held::assert_still_uploading` proves an action finished before the
  transfer by order, never by elapsed time. The limit is one budget for both
  directions of that Mac, so a test that downloads during the hold allows
  for that with a longer liveness limit. Hold a transfer with a large file,
  not a very low limit: rclone's limiter hands out about 1 MiB at a time, so
  at 4 KiB/s every small transfer behind the held one waits minutes for its
  turn.
- **The TUI.** `tui::Tui` opens the binary in a pseudoterminal
  (`portable-pty`, already a dependency) and keeps its screen in a `vt100`
  parser; `tui::Stub` makes a stub script the Mac's `claude_cmd` that records
  each start and its arguments in a file, so a test sees the main session,
  the daily-triage session (`/triage`) and a receiver run start.
  `receiver` enables SMS for the workspace and posts a Twilio-signed message
  to the shared server the TUI elected.

Run the whole file, or one of its modules by name:

```sh
cargo test --profile fast-test --test sync_engine
cargo test --profile fast-test --test sync_engine never_blocks::
cargo test --profile fast-test --test sync_engine r_cases::r4_concurrent_edits_keep_both_versions
```

`tests/*.rs` reach into the crate via `brain::module::Symbol` because
`src/lib.rs` re-exports the modules. A binary-only crate has no library to
link integration tests against, so `lib.rs` exists purely for that.

## Mocking strategy

We introduce a seam **only** when the real implementation crosses a
process / shell / terminal boundary, and even then we prefer pushing the
logic to a pure function over mocking:

- **No mock for the filesystem.** `entry::collect` runs against real temp
  dirs (`tempfile`). Real walkdir behavior (hidden filter, depth) is the
  spec.
- **One focused seam for terminal lifecycle.** A recording operations
  implementation verifies Brain's acquisition and restoration decisions. It
  does not emulate crossterm or a terminal. Navigation and matching remain pure
  (`handle_key`, `App`), and only `TerminalSession::acquire` touches
  `/dev/tty`.
- **No mock for the config store.** `settings` schema resolution runs against
  an explicit in-memory map, never the real `<brain-root>/.config/config.json`.
  That's a value seam, not a mock.

**Production modules don't get test-only methods.** Setup helpers live in
the `#[cfg(test)]` block (unit) or inside the integration test file.

## Commands

The repository is a Cargo workspace whose `default-members` are both the
root `brain` package and `crates/brain-sync`, so plain
`cargo test --profile fast-test` and `cargo clippy --release --all-targets` at
the root cover both crates, the same as adding `--workspace`.
`cargo test --profile fast-test -p brain-sync` is the sync engine's fast loop:
it builds and tests only `crates/brain-sync`. See
[sync-engine.md](sync-engine.md) for the engine's test commands.

```sh
# everything in both crates, including process and installer integrations
# (several minutes)
( cd path/to/brain && cargo test --profile fast-test )

# one module's unit tests
cargo test --profile fast-test picker::

# one integration file
cargo test --profile fast-test --test entry_collect

# persistent receiver intent, exact-record isolation, and shared transition
cargo test --profile fast-test --test receiver_enablement

# isolated M1 PTY / loopback-model / compatibility fixtures (Python)
python3 -B -m unittest discover -s tests/fixtures/m1
```

Process-level agent probe and integration tests use a shared, content-hashed
compiled native fixture (`tests/support/fixture_bin.rs`, wired via
`src/agent/compiled_fixture.rs` and `tests/support/compiled_fixture_{core,wrap,repo}.rs`)
so test executables satisfy native Mach-O/ELF preflight screening without
spawning slow interpreter wrappers. Newly compiled fixtures warm once outside
probe budgets, hard-linked installs refresh stale inodes atomically, and
wrapped `#!` test scripts execute through their standard interpreter rather
than direct per-inode script `execve` so parallel macOS runs do not stall in
the OS first-exec scanner inside the 2 s `VersionHelp` cap.

```sh

# selected-record provider setup, users, URLs, and ingress stability
cargo test --profile fast-test --test receiver_setup_workspace

# workspace documentation contract
cargo test --profile fast-test --test workspace_docs

# strict lint for both crates (pedantic + nursery are on)
cargo clippy --release --all-targets -- -D warnings

# skill-script gate
python3 -m unittest discover -s skills/todo/scripts/tests

# manual privacy gate (replace the value with the exact reviewed branch base)
privacy_review_base=REVIEWED_BRANCH_BASE_SHA
git diff --name-status "${privacy_review_base}..HEAD"
git diff --unified=0 --no-ext-diff "${privacy_review_base}..HEAD"

# Phase 5 composed and gated transport/lifecycle coverage
cargo test --profile fast-test --test multi_workspace_acceptance -- --nocapture
cargo test --profile fast-test --test multi_workspace_migration -- --nocapture
cargo test --profile fast-test --test sync_local -- --nocapture
cargo test --profile fast-test --test watch_local -- --nocapture

# source-format and patch hygiene
cargo fmt --check
git diff --check

# verbose
cargo test --profile fast-test -- --nocapture
```

### The `fast-test` profile

`[profile.fast-test]` in `Cargo.toml` inherits `release` and turns off what
only the shipped binary needs: link-time optimization, one codegen unit per
crate, and stripping. It also compiles incrementally. The tests check the same
optimized code either way, but `--release` repeats the link-time work for each
of the 155 test binaries after every edit (7 to 10 minutes), where `fast-test`
takes about 22 seconds. `run.sh` and `install.sh` still build `release`, which
is what ships, and the live matrices run it for every case except those on
[the test-lease build](#the-test-lease-build), which is a `fast-test` build.

A test that builds something with cargo itself must build it for the profile
the tests run in, or it pays for a second, optimized build. `profile_of` in
`crates/brain-sync/tests/support/example.rs` finds that profile.

### Plain fsync under cargo

`.cargo/config.toml` sets `BRAIN_TEST_PLAIN_FSYNC=1` for every process cargo
runs: test binaries and the `brain` processes they spawn. Durable writes in
`crates/brain-sync/src/durable.rs`, which brain imports as
`brain_sync::durable` (and the sync ledger's SQLite `fullfsync`) then use a plain `fsync` instead of macOS `F_FULLFSYNC`,
which waits for the drive to empty its whole write cache. Every fresh test
workspace installs the bundled skills with dozens of such flushes, and the
drive serves them one at a time, so parallel tests used to stall each other:
`workspace_cli` took 60 s instead of 9 s, and a loaded run of
`receiver_setup_security` took 80 s. Only the exact value `1` switches it on.
A test binary run directly, without cargo, gets real `F_FULLFSYNC`; export the
variable to match cargo. `brain` started by `run.sh`, `install.sh` or a shell
never sees it.

Two rules keep it working, because one real flush makes every parallel test
wait:

- Production code flushes with `sync_durably()` from `brain_sync::durable` (the
  sync engine also with its `flush_drive()`), never with `sync_all`, `sync_data`
  or `fcntl_fullfsync`. `tests/module_structure/durable_writes.rs` fails on those.
- A test that starts `brain` with `env_clear()` sets the variable again
  (`brain_sync::durable::PLAIN_FSYNC_VAR`). The skill refresh, which clears the
  environment of the target it runs, passes the variable on when it is set.

A wait for another skill update lasts up to 30 s. A test that needs it to run
out sets `BRAIN_TEST_SKILL_WAIT_MS` on the `brain` it starts; the variable can
only shorten the wait.

Tests wait on a condition by sleeping a few milliseconds between checks,
never by spinning on `yield_now`: a spinning waiter competes for the CPU with
the very process it waits for.

Spawned `brain` processes in tests must never inherit the terminal's stdin: use
`tests/support/brain_command.rs` or configure `.stdin(Stdio::null())` (or a
closed pipe) so interactive prompts such as missing-persona onboarding cannot
hang a terminal test run, and detach the controlling terminal (`setsid`) when a
test explicitly expects a direct `/dev/tty` prompt to fail.
`tests/test_stdin_isolation.rs` enforces the stdin rule across `tests/` and
`crates/brain-sync/tests/`.

## Adding a test the right way

1. RED first. Add the assertion, build, confirm the failure matches what
   you expect.
2. Implement to GREEN with the minimum code.
3. No new mock unless you cross a process / shell / terminal boundary —
   push the logic to a pure function and test that instead.
4. Setup helpers go under `#[cfg(test)]` or in the test file, never as
   `pub fn make_test_*` on a production module.
5. If the behavior is user-visible (a new key, palette row, or config
   variable), update the relevant `docs/` file in the same change.

Receiver enablement tests under `command/server/receiver/enablement/tests.rs`
keep persistent intent separate from live process state. They cover the shared
pure transition, exact selected-record mutation, stale identity rejection with
byte preservation, authoritative control refresh, reduced clap grammar, and
dynamic labels in both palette models. Lifecycle tests use injected instants or
bounded polling; they never depend on fixed sleeps.

## Temporary sharing coverage

`tests/share.rs` exercises duration aliases, the seven-day cap, cwd/absolute
resolution, invalid paths, workspace containment, and CLI parsing.
`tests/share_cli.rs` runs the compiled CLI against a temporary workspace to
verify path, expiration, and missing-configuration errors without cloud IO.
`tests/share_archive.rs` opens real archives to verify recursive exclusions,
ordinary JSON/hidden-file preservation, empty directories, regeneration without
self-inclusion, symlink omission, and protected symlink destinations.
`share::remote_tests` covers private-bucket checks, crypt/config refusals,
endpoint restrictions, B2/S3 name-encoding parity, and signed-expiry validation.
`share::workflow_tests` proves identity and lock gates precede writes and failed
uploads cannot yield a link. TUI tests cover cross-view selection, input errors,
default expiry, modal rendering, and child progress/result/cancellation.
All fixtures are temporary; these tests do not use a real Backblaze account.

Native removal UI tests inject the service runtime while recording frontend
transport activity. They exercise confirmation, cancellation, policy rebuilding,
late-generation rejection, stale-preview consent, recovery after closing, recovery
with no selectable task, and selection/focus preservation. A real native worker
test holds task ownership while preview and apply are submitted, proving lock
waits occur off the event loop, then checks status/resume/abandon results. Queue
coverage proves one executing worker, latest-preview coalescing, and preservation
of apply/status/resume/abandon requests. UI coverage rejects repeated execution
keys while Running, including close/reopen, and checks relationship previews.
The modal's `d` shortcut confirms the captured preview from either selection,
while Enter still defaults to Cancel. Modified keys and unavailable deletion
states cannot confirm. Successful deletion dismisses only its own modal; warnings
and errors remain visible.
Maintenance command tests verify dependency and survivor cleanup through actual
canonical files. Planner/executor cases cover scoped notes, archive ambiguity,
invalid history, frozen scope and survivor UUIDs, reference collision handling,
legacy canonical bytes, and missing-notes crash recovery. All workspaces and
agent transports in these tests are synthetic.


### Composite removal acceptance

The actual CLI and the App's default native removal worker consume the same
persisted UUIDs and three-task dependency chain. Both preview without writes,
confirm an explicit middle-task rewire, and compare CSV, archived project
metadata and agenda output against shared, hand-derived after-images. The App
fixture also records zero agent launches or prompts through confirmation and
commit. Fake-adapter acceptance combines a partial cancellation failure,
status-based reconciliation, one canonical commit, a committed PDF warning and
repeated receipt replay that preserves later task and agenda edits.

The two-root compatibility sequence upgrades distinct extensions with routine
auto-sync disabled, parks and remounts one root, then performs acknowledged
downgrade through an old target stub and repeats after remount. The stub itself
supplies the rendered bytes; both roots retain their own source customization
and revision-0 receipts. Actual historical-binary replica tests and installer
protocol tests remain separate evidence, as described below.

`workspace_setup_startup` covers the preparation boundary through actual CLI
calls: legacy and current identity repair, Create/Attach migration, reached and
omitted managed entries, earlier failures, strict invalid target refusal,
committed local setup followed by a foreign refresh failure, unchanged failed
stamps, cancellation and unavailable peer roots. Existing workspace migration
acceptance retains unresolved-assignment no-write refusal and full idempotent
rollout. First-run coverage explicitly treats a managed `.agents` registry as
infrastructure while captured user content still prevents seeding.

### Managed-skill compatibility repair

`tests/task_deletion_skill_migration.rs` runs the actual binary with isolated
HOME/config directories, synthetic portable roots and global-registry sentinels.
It covers all-root ordering, unavailable/remounted roots, read-only legacy
registry normalization, alias validation, identity failures, full receipt
currentness, missing-file repair, modified-file protection, source changes and
failed-stamp recovery. Hook faults use a regular file at `.brain`, avoiding
permission fixtures whose behavior depends on the test process's privileges.
The explicit repair still emits one JSON document and attempts independent roots
after startup failure; ordinary startup remains fail-fast. Skills unit tests
cover the optional preference boundary, TUI currentness, retained failed attempts
and logger-failure reporting. No live workspace or provider is used.


Installer tests separate modern script source from old target source, record
helper/target identity and exact argv, and exercise frozen artifact binding,
retention, cleanup and failed phases. A preserved historical installer fixture
from 0.101.0 is rejected by the actual modern binary before replacement.
`task_deletion_skill_refresh` tests target replicas, revision-0/1 publication,
missing roots, digest binding, source and ownership protections. Default tests
are portable and offline. The optional actual-legacy acceptance test requires an
explicitly supplied audited executable; no compiled binary or download is stored
in the suite:

```sh
BRAIN_TEST_LEGACY_BINARY=/absolute/path/to/audited-brain-0.101.0 \
  cargo test --profile fast-test --test task_deletion_skill_refresh actual_legacy_target -- --ignored
```

That fixture always uses temporary HOME/XDG, synthetic roots and private replica
inputs. It verifies actual target bytes, extension application, nested binary
plugin data, unchanged real configuration/sources, absent missing roots and
revision-0 DB receipts. Removal unit fixtures verify local committed-journal
settlement and refusal of unresolved/running operations without adapters.

Automatic compatibility lock coverage uses an injected monotonic clock and poll
callback to prove release before the deadline, refreshed publication visibility,
identity changes during contention, capped polling, elapsed and success-boundary
expiry, immediate nonbusy errors, and unchanged explicit busy behavior. A real
CLI held-lock case preserves the old machine stamp and managed/receipt bytes on
timeout. The original eight concurrent status probes and twenty simultaneous
workspace creates retain their concurrency and behavioral assertions.

Concurrent cache creation revalidates an AlreadyExists winner as a genuine
non-symlink directory. Deterministic tests preserve file, symlink and socket
collisions, refuse a vanished winner and propagate other IO errors. Compatibility
wait notice tests pin first-busy-only emission, plain NO_COLOR stderr, and one JSON
stdout object through actual CLI dispatch.

Receiver server fixtures acquire their existing single-process lifetime permit
before real CLI startup preparation, and carry that same RAII permit through
election, spawn and cleanup. This bounds cold setup IO under the existing
resource policy while preserving worker/request concurrency and the original
three-second readiness deadline; preparation/election unwind releases ownership.


Removal regression coverage bounds shared-DAG expansion by instrumented visits,
checks named consent relationships and private-data exclusion, injects unreadable
receipts after local and external effects, and checks actual modal danger styling
and available controls. Managed-repair command fixtures cover modified generated
content, core overrides and target input categories while preserving user bytes.
Installer stage cleanup is exercised with an injected chmod failure.

Native deletion dialog regressions exercise default cancellation, deliberate
selection, dependency preview refresh without execution, stale-plan consent,
running/recovery fencing, and the real native deletion worker. Focused Ratatui
checks cover hidden internal identifiers, affected relationships, danger styling,
and navigation/scroll help remaining visible in a narrow viewport.


Optimistic task mutation coverage combines pure per-job projection tests with
real temporary-workspace lock tests. Completion and deletion confirmations must
close and project their effects while ownership is held, remain responsive to
navigation and refresh, and persist after release. FIFO previews observe earlier
mutations, UUID capture survives ID reassignment, duplicate habit completion is
idempotent, and all accepted results settle despite newer modals. Controlled
responses pin independent recovery retention, pre-creation failures, committed
refresh warnings and stale consent. Disconnect tests reconcile canonical evidence
without replay; typed SQLite tests distinguish contention from other failures.
Ratatui checks verify a persistent saving indicator and read-only preview copy.
The aggregate architecture guard explicitly permits immutable identity capture
and semantic projection operations while retaining private row ownership.

Queue settlement regressions also cover failed status checks retaining recovery,
revision-fenced worker snapshots preserving newer edits and external deletions,
and asynchronous reconciliation revealing committed habit recurrence. Pure
snapshot-order tests cover revision invalidation and recaptured evidence.

Post-commit projection tests cover reopened completions and restored removals,
worker snapshots both before and after settlement, rejected snapshots followed
by fresh FIFO evidence, and independent refreshes that preserve pending effects.
Removal reconciliation tests reject contradictory fingerprints and unreadable
operation records without replay, and explicitly cover the missing-operation
receipt fallback.


Generated-skill sync boundary tests use real local rclone pairs to cover fresh
resync, pull, bidirectional sync, automatic upload, and an upgrade from listings
that previously included skill outputs. The upgrade retains a pending note
deletion, preserves both competing note edits, transfers extension sources, and
leaves divergent generated bytes untouched. A preview runs against a filtered
copy before the real transition. Baseline unit tests cover exact original
backups, active/recovery listing families, idempotence, quoted/newline filenames,
nested portable skill assets, unknown versions, and refusal of symlinked
listings. Real watcher tests distinguish generated-file edits from portable
extension edits.


### Coherent workspace package publication

The focused tests under `skills::install_transaction::package*` use temporary
roots and `InstallIdentity::sandbox_with_cache`. They exercise real filesystem
staging, complete before-image comparisons, rollback and committed recovery for
skills, references, frontend links, the managed AGENTS region, supported config
patches and legacy source projections together. Fault injection covers staging,
each backup/install rename, manifest publication, failed stamps and partial
disposal. User extras, unowned instruction text and file modes remain observable.

Conflict coverage rejects arbitrary artifact paths, foreign frontend entries,
external document/source symlinks, modified managed regions and changed canonical
projection inputs before mutation. Mid-plan and post-crash edits retain recovery
evidence. Legacy export is checked against the actual schema-1 field set, not
just a changed schema number. Existing skill-only schema-1 recovery suites remain
part of the release gate. No test installs a binary or edits a live workspace.

Retained-archive cases include corrupt content, symlink leaves, rehashed foreign
root/UUID records and forged restoration history. Target-contract cases preserve
exact user override order, retain duplicate-looking unknown text, and cover a
missing frame/document without replaying stale user prefixes. Exclusive staging
and backup creation rejects preexisting destination links without touching their
targets.


Task10 acceptance lives in `tests/brain_skill_migration/`: old and current-version
startup, explicit installer provenance, narrowed capability preservation, safe
seeding, sync ordering and interrupted receive recovery. The local-only Python
rclone boundary uses isolated roots and kills only its own fixture Brain process
after writing AGENTS but before its extension. Retry verifies exactly one pull,
required prerequisites, pending-state gates and retained completed conflicts.
Generation tests use barriers to publish between preparation and adapter launch
and verify all three frontends retain one instruction/extension generation.
Machine-skill coverage proves disabled optional sync cannot read new raw workspace
extensions; package archive tests validate the retained snapshot too.

The same-actor launch regression decodes the pi fixture's real `--skill` argument,
prepares a second generation, and verifies both original paths and no-write reuse.
Decoded Claude/Codex payloads verify the exact selected catalog, narrow read-only
exception and preservation of preexisting configured instructions.

Permissions acceptance invokes only the fixture Brain process under a permissive
child-shell umask and verifies retained snapshot state remains 0600. No parallel
unit test mutates process-global umask. Empty-root coverage includes disabled raw
optional edits and proves unknown/modified frames fail ownership before PARA writes.

Generation/catalog adapter tests live under `src/agent/generation_tests/`, within
the concrete-frontend architecture boundary. Receive and receipt tests use child
process exit to leave committed WAL-only evidence, then prove read-only inspection
does not create source sidecars. Snapshot fixtures check bounded unstable capture,
private modes and cleanup. Current-package fixtures prove no sync-state creation
and distinguish active ownership from a persistent unlocked file. Existing
concurrent status/create guards and read-only task-removal checks remain intact.
Pending repair coverage retains failed evidence, consumes one transfer and refuses
completed mismatches; local-rclone convergence exercises the same recovery path.
Explicit refresh fixtures also redirect the sync directory and final lock, proving
outside sentinel files and links survive refusal without package publication.
Completed-receive diagnostics cover invalid extension bytes and a failed receipt
write, including retained evidence and retry. Nested-cause tests check JSON/text
redaction, and the actual instruction mismatch still identifies its AGENTS target.

The installer package regressions are split between `tests/brain_skill_migration/`
(`installer`, `downgrade`, `source_projection`, `invocations`, `replacement`) and the existing task-deletion refresh
suite. Actual historical roundtrips are opt-in: supply audited `BRAIN_TEST_LEGACY_BINARY`
(0.101.0) and `BRAIN_TEST_105_BINARY` (0.105.3), then run the ignored downgrade case.
Run the two existing ignored actual-target refresh cases with the same 0.101.0
fixture. These tests isolate HOME/XDG/TMP, never replace the real installed binary,
and exercise upgrade, down, old ordinary sync and re-upgrade without model calls.
Finalization tests include a cfg(test)-only contender at the Rust replacement
boundary, candidate changes and retry, and a real modern ordinary command already
waiting on workspace sync. Shared-lock ordering and compiled-versus-disk version
policy are deterministic unit tests. Historical TUI refusal uses live PID evidence
without launching a frontend. Isolated actual-helper tests cover migration/apply
failure and retry; shell fixtures cover protocol selection and unsupported old
modern coordinators. No production test bypass or transition ticket is used.


### Focused-skill release verification

The [2026-10-26 verification record](verification/brain-skills-2026-10-26.md)
separates deterministic compiler/migration/native transport guarantees from
independent synthetic skill execution. The bundled/rendered navigation validator
inventories every file, including binary plugin assets; only Markdown targets
receive heading-anchor validation. It covers empty, legacy, canonical, equivalent
mixed customizations and plugins, plus missing-file/anchor negative controls.

The large-state regression uses real valid SQLite databases and committed WAL
above 64 MiB. Patch startup pins source hashes/mtimes and package bytes. A
same-version startup additionally checks availability and logical preservation,
because existing historical schema callbacks may checkpoint the live WAL before
compatibility observation. Direct receipt and pending-receive cases separately
prove WAL visibility without source sidecars. Recovery fixture startup failures
retain child diagnostics before temporary-home cleanup; deadlines are unchanged.

Concurrent workspace-create fixtures capture every child's output and report all
failed writers together. A deterministic sync-lock test releases the owner after
kind observation and before acquisition; controls retain live-owner, symlink,
directory and socket refusal. Receiver CAS tests join their released worker and
assert its Result, mutex ownership and persisted job, retaining production and
phase deadlines without an unrelated one-second result busy-spin assumption.

The concurrent-create integration sends all 20 requests together. It checks exact
initial state and final membership for every acknowledged creation, and validates
that a documented pre-commit registry contention refusal creates no row or root.
Only the native exit-1 LockTimeout rendering is accepted; unrelated errors and
post-commit failures remain failures. At least two successes are needed for this
fixture's lost-update oracle. This is not a promise that 20 durable creates always
finish within the registry's existing ten-second acquisition budget.


Workspace-instruction replacement regressions cover oversized arbitrary documents,
old mixed managed documents, extension preservation, repair at equal versions, and
idempotent publication. Historical instruction receipts remain covered by journal
recovery and downgrade tests. All three frontend delivery tests source customization
from extensions and verify obsolete inline guidance does not reach the launch.


Installer receive recovery acceptance lives in
`tests/brain_skill_migration/install_receive.rs`, reusing the focused temporary
workspace/SQLite and local rclone transport fixtures. The real installer and
coordinator run against temporary HOME/state and custom bin/name paths; only cargo
and remote transport are replaced. Cases cover recovery then publication, offline
failure and retry, active sync, existing/completed and newly received conflicts,
repeat interruption, local/remote identity refusal, completed local reconciliation,
clean offline preparation, and refusal to escalate into baseline/check-access
repair. The existing installer preflight tests continue to prove pending receives
are refused without mutation when preparation has not completed.


Pending deletion tests hold real task-store ownership while requesting a native
preview, including a preview queued behind a waiting mutation. They verify
that apply waits, unrelated CSV edits survive, and changed target data or new
dependencies reject the deletion without modifying files. A composed TUI test
checks immediate hiding, retention across refresh, restoration of the synced
row and the status-line cancellation message.

### Live updates and compatibility-epoch guards

- **Compatibility contract guard** (`startup_migration::compat`).
  `runtime_compat_epoch_contract_guard` pins `RUNTIME_COMPAT_EPOCH` (`4`) alongside
  `CONTROL_PROTOCOL_VERSION` (`3`), `CURRENT_SCHEMA_VERSION` (`14`),
  `REGISTRY_SCHEMA_VERSION` (`5`), `USERS_SCHEMA_VERSION`, `TASK_SCHEMA_VERSION`,
  managed skill `compatibility_revision`, and sync-v2 `Profile::Current` schema
  version so any breaking protocol or schema bump forces an explicit decision
  about the compatibility epoch. Pure unit tests cover `install_direction`,
  `instance_compatible_with`, and `decide_install_plan` across same-epoch,
  breaking-epoch, chained-pending (including `minimum_settler_epoch`), and
  downgrade inputs.
- **Live registry, metadata, and TUI update notice** (`startup_migration::{live,pending,live_updates,invocation,runner}`, `tui::update_notice`).
  Unit tests exercise kernel-locked `LiveGuard` registration, crash reaping,
  corrupt/legacy conservative epoch-`0` fallback, `stop_idle_background_server`,
  atomic mode-`0600` `installed-version.json` / `pending.json` IO, earliest
  `from_version` preservation on chained deferrals, bounded exclusive waits on
  `startup.lock`, dual-lock downgrade enforcement, deferred settlement, pure
  escape-hatch classification (`killall` and `server status`), and pure TUI
  update detection/formatting and dynamic **Restart brain** palette labels.
- **End-to-end live-update integration suite** (`tests/live_updates/`).
  Real-process tests run the compiled `brain` binary against isolated `HOME`
  and `BIN_DIR` fixtures to verify same-epoch `__refresh-workspace-skills`
  replacement while live TUI and server guards are held, exit code `75` plus
  escape-hatch bypasses and automatic settlement on pending breaking
  migrations, chained pending deferral preserving the earliest `from_version`,
  downgrade refusal under active live guards or pending migrations, and full
  cleanup after settlement when reverting past 0.120.0 to 0.119.14.

## The milestone gate

The full gate is: the offline suite, clippy, and the two live matrices, all on
one commit. The matrices drive a real terminal, real agents and real clocks, so
they are most of its cost. Four rules keep that cost to one run:

1. **Run the offline checks first, once.** `cargo test --profile fast-test`
   already runs every suite, so do not run subsets of it before or after.
   Fix what it finds before starting the matrices.
2. **Ask whether the matrices are needed.**
   `scripts/gate_scope.py <last commit whose matrices passed>` prints
   `not needed` when only documentation and Brain's own version number changed
   since then. The earlier evidence still holds. Everything else needs a new
   run, including `skills/` and `templates/`, which are compiled into the binary.
3. **Do not rerun a matrix for a flaky case.** Both runners
   (`tests/fixtures/m1/schedule.py`) rerun up to 5 failed cases themselves,
   each alone, and a case must pass 3 times in a row to count as passed. Its
   row then carries `flaked` with the first failure's reason, and the run and
   `--validate` name it. Track each flake as a task. More than 5 failures mean
   something is broken: nothing is rerun.
4. **Watch it.** The runners print `[k/N] PASS|FAIL <case> <seconds> s` on
   stderr as each case finishes, with the reason of a failure, so a broken run
   can be stopped early: Ctrl+C drops every case that has not started and waits
   only for the ones that are running.

To work on a few cases, name them: `scripts/check_m1_trust.py --cases A02:pi`
or `scripts/check_m2_sessions.py --cases P03:pi`.

### All-pairs rows

`A03`, `P01`, `P02` and `P11` each have three axes, such as frontend, view and
panel side. They run every pair of values from two axes, not every triple
(`tests/fixtures/m1/pairs.py`): 39 live cases instead of 78. A fault in how two
of the values interact still has a case; one that needs an exact triple may
not. For `P02` a unit test in `src/main_view.rs` holds the full table of startup
views. The other three rows have no such table. When adding an axis to a live
row, ask first whether a unit test can hold the table and the live row only
prove that it is wired up.

### The test-lease build

Receiver recovery waits for real leases: 90 s for an agent to accept a job,
300 s for it to make progress, 5 s before a retry. A live recovery case spends
its minutes in those waits. Brain built with the `test-leases` Cargo feature
waits 15 s, 30 s and 1 s instead (`src/test_leases.rs`). The rest of its source
is the same. It is built with `fast-test`, so without link-time optimization:

```sh
# the shipped binary, its screen reader, and the test-lease build. The last one
# has its own directory, so nothing can install it or run it by mistake.
cargo build --release --locked --bin brain --example m2_screen
cargo build --profile fast-test --locked --bin brain --features test-leases --target-dir target/test-leases

python3 -B scripts/check_m2_sessions.py --matrix all --brain target/release/brain \
  --lease-brain target/test-leases/fast-test/brain \
  --supported-dir <supported-tools-dir> --results <outside-repo.jsonl>
```

`check_m1_trust.py` takes the same flag. The trust boundary:

- **The choice is made at compile time.** There is no variable, setting or flag
  that shortens a lease in a running Brain, and a shipped binary does not hold
  the short values. `tests/version_cli.rs` proves it lacks the build's marker.
- **The runners check both files.** They look for the marker, and refuse a
  `--brain` that has it and a `--lease-brain` that does not. They also refuse
  two builds of different versions, such as a test-lease build left from an
  earlier commit.
- **Only cases that wait for a lease use it** (`uses_test_leases` in
  `tests/fixtures/m1/lease_build.py`): `A03` except
  `fresh-followup-dup-unrelated`, `P13`, and the `P15` recovery roles. `P14`
  checks the delivery retry schedule, so it keeps the real one.
- **Two of them stay on the shipped binary** (`CANARIES`): one interrupted
  recovery and one pre-acceptance retry, which wait out the real leases.
- **Every row names its binary.** `binary_sha256` is the one that ran, and a
  row from the test-lease build lists `test-lease-build` among its
  `simulated_components`. `--validate` takes `--lease-binary-sha256` and checks
  each row against the build it should have used.

Without `--lease-brain` every case runs on the shipped binary.

## M1 Prompt-Free Trust Acceptance Harness

- **Offline release test (`tests/m1_harness.rs`):** Runs `python3 -B -m unittest discover -s tests/fixtures/m1` with null stdin and zero network or installed frontend requirements. Verifies forged-row rejection (zero turns, leaked sentinel, duplicate delivery, completion-only snapshot, missing/duplicate keys, and repo-local output path refusal).
- **Real-binary matrix script** (Claude, Codex and pi):
  - `python3 -B scripts/check_m1_trust.py --brain target/release/brain --supported-dir <supported-tools-dir> --matrix all --results <outside-repo.jsonl>`
- **D42 / M1-F18 launch-compatibility gate (`tests/fixtures/m1/d42.py` & `src/tui/app_brain/tests/launch_compatibility.rs`):**
  - `python3 -B tests/fixtures/m1/d42.py --self-test` verifies 8 negative validator controls (`failed_exec`, `timeout`, `nonzero_exit`, `null_pty_exit`, `multiline_version`, `swap_failed_exec`, `absent_turn`, and `missing_ready`).
  - `python3 -B tests/fixtures/m1/d42.py --brain target/release/brain --supported-dir <codex-dir> --results <outside-repo.jsonl>` runs isolated loopback-only `doctor` and public-PTY end-to-end checks against the real Codex in that directory and a compiled stand-in that reports `0.177.0`: too-old refusal with zero spawns, unwrapped real Codex nonce-correlated `LoopbackModelServer` turn and `0600` ready marker, same-TUI swap from the stand-in to the real Codex followed by a real nonce-correlated turn, missing-calibration fail-closed refusal, and reverse-swap (real Codex to the stand-in) fail-closed refusal.
  - Unit tests in `src/tui/app_brain/tests/launch_compatibility.rs` and `src/agent/controller/preparation/binding_tests.rs` cover Main, saved-mapping preservation, Additional, Skill, ordinary Email/SMS receiver exhaustion (bounded pre-spawn `launch-planning` retries with zero spawns and zero `brain_sessions` rows), recovery Email/SMS receiver refusal, Codex Node package missing-vendor fail-closed rejection, and post-spawn failed-shutdown lock retention blocking duplicate spawns.
- **Pinned host builds & PATH:** Verified against `claude 2.1.345` and `claude 2.1.358`, `codex-cli 0.178.0` and `codex-cli 0.180.0`, and `pi 1.10.0`. Every evidence row explicitly lists `real_components` separately from `simulated_components` (local model endpoints, simulated SMS/email delivery, and release boundary tests) and writes exclusively to mode `0600` JSONL outside the repository.
- **Linked Claude settings:** Every live Claude home keeps `settings.json` under `dotfiles/` and links it into `~/.claude/`, the way a dotfile manager does, so each run also covers reading settings through a link.
- **No saved trust answer:** Except in the `trusted` cases, every live Claude starts in a folder that the user's `.claude.json` marks with `hasTrustDialogAccepted: false`, as many real folders are. `test_fixture.py` pins the mark.
- **What these runs cannot see:** They use a disposable home and an API key, so they never exercise a claude.ai login or the developer's own Claude configuration. Before merging a change to how Brain launches an agent, also open the built binary once in a real workspace (`target/release/brain -w <workspace>`) and see the agent reach its prompt.
- **Per-case matrix coverage (56 rows):**
  - `A01:<frontend>:{fresh,trusted}-{canonical,alias}-{default,custom}` (24 rows): full frontend × trust-state × workspace-selector × command-variant cross product exercising Main turn, Additional session (`Start new brain session`), `Ctrl+N` conversation rotation, orderly `Ctrl+Q` relaunch with exact Main + Additional native session ID continuity, and unchanged user trust state across all 3 tested frontends (`claude`, `codex`, `pi`, seeding `~/.pi/agent/trust.json` for `pi`). Note: `codex-cli 0.178.0` emits its first root session-start event (writing DB-authorized `lifecycle/ready`) on first thread/turn start rather than at idle composer; A01 and positive A03 rows still strictly require a verified `lifecycle/ready` marker before passing.
  - `A01:<frontend>:restart-palette` (3 rows): separate `Ctrl+P -> Restart brain` palette action using an isolated fixture copy of `brain` with pre-restart turn, post-restart turn, and exact native session ID continuity.
  - `A02:<frontend>` (3 rows): skill session missing-token `400` rejection, wrong-token ignored, valid one-time token `200` closing the tab exactly once, replay ignored, and zero durable manual/receiver bindings; uses a disposable compiled Mach-O argv-forwarding launcher (`tests/fixtures/m1/launcher.py`) over a private `0600` Unix socket for in-memory token handshake (never scraping global `ps` or persisting tokens to disk).
  - `A03:<frontend>:{sms,email}:{fresh-followup-dup-unrelated,pre-accept-retry,interrupted-recovery,forced-failure}` (12 rows, every pair of frontend, channel and scenario): per-channel fresh + duplicate + follow-up + unrelated queued job with per-answer exact-once provider counts, deterministic pre-acceptance retry on original `job_id`/`job_token` with new attempt instance (via disposable compiled Mach-O launcher failing Attempt 1 pre-exec and execing the real installed binary on Attempt 2), interrupted accepted same-session recovery on unwrapped real installed frontends resuming the exact original `conversation_id` and native session ID, and deterministic forced terminal exhaustion (all 3 attempts failed pre-exec via compiled launcher) emitting exactly one `unavailable-notice` with zero final answers.
  - `A04:<frontend>` (3 rows), `A06`–`A08:<frontend>` (9 negative-control rows), `A09:claude` (1 row), and `A10:all` (1 row).

### M2 Optional-Panel & Session-Lifecycle Public Acceptance Harness

- **Python PTY prerequisite & intentional teardown (`tests/fixtures/m1/terminal.py`, `pty_spawn.py`, `pty_reap.py`):** The public PTY harness requires a Python runtime exposing `os.waitid`, `os.P_PID`, `os.WEXITED`, `os.WNOHANG`, and `os.WNOWAIT` so `_peek_exited` can observe child termination without prematurely reaping the process-group leader. `assert_waitid_wnowait_available()` aborts preflight before spawning the first PTY if any primitive is absent. `spawn_pty` (`pty_spawn.py`) opens a non-inheritable `pty.openpty()` pair and launches the child via fork-free `os.posix_spawn(..., setsid=True)` through a cached, pre-warmed native `pty-exec` trampoline (`TIOCSCTTY`, `close_extra_fds`, `umask(0077)`, `chdir`, `execv`) so multi-threaded matrix workers never call `pty.fork()` or leak `master_fd`s. During the event loop, `run_pty` checks `_peek_exited(pid)` both before evaluating `stop_when()` and immediately after `stop_when()` returns `True` so a pre-stop `SIGTERM`/`SIGHUP` death never sets `stopped_early=True`, exposes live read-only OS-sampled descendant children via `live_observed_frontend_children()` (cleared on exit/reset, never synthesized), and during intentional teardown `_terminate_group` closes `master_fd` via `after_first_signal` right after `SIGTERM` to prevent macOS `?Es` tty-drain stalls and waits up to 1.0 s to reap post-`SIGKILL` exits. `CompiledFixtureLauncher.__enter__` (`launcher.py`) warms each freshly compiled Mach-O inode once via `_BRAIN_M1_LAUNCHER_WARMUP=1` (exiting 0 without invoking the real binary) so macOS `syspolicyd` evaluation happens outside Brain's 2.0 s `VersionHelp` probe window. Covered by `tests/fixtures/m1/test_d94_reliability.py`.
- **Deterministic readiness, child-sampling & cancellation sync (`tests/fixtures/m1/ready_gate.py`, `receiver_recovery.py`, `m2_p14_launch1.py`, `m2_p14_delivery.py`, `m2_p15_roles.py`, `m2_p15_receiver_role.py`):** `advance_turn_observation_hold` and `attempt_observation_ready` keep `A03` positive receiver turns (`fresh-followup-dup-unrelated` turns 1-3, `pre-accept-retry`, and `interrupted-recovery` Attempt 1 pre-SIGKILL plus Recovery Attempt 2), `P14` Launch 1 (`n1`/`n2` non-aborting holds, requiring distinct real children and ready launches across Jobs 1 and 2), `P14` Launch 2 (`n3` before `Alt+L`/`Ctrl+X`), `P15` non-receiver roles (`skill`, `main`, `additional`), and `P15` ordinary/recovery receiver turns held until both real on-disk `lifecycle/ready` markers and distinct real OS-sampled descendant child processes are observed within a bounded 5 s window (excluding transient `node`/`nodejs` launcher wrappers via `launcher_comms_for_frontend` strictly for `codex`, never `pi`; zero arbitrary sleeps, zero synthesized evidence). `advance_cancel_hold` keeps `P14` Launch 2's loopback model hold armed after `Ctrl+X` until SQLite evidences the target job's `unavailable-notice` promoted out of `cleanup-gated` (or surfaces `answer_won` / bounded `timed_out` immediately and exits via `Ctrl+Q` so product faults are never masked and cleanup runs on every exit), and `runs_provenance_complete` fails `P14` closed unless `ready_cnt >= 3`, `sess_cnt >= 3`, and both launches contribute genuine per-launch children (`>= 2` in Launch 1, `>= 1` in Launch 2). Covered with positive and negative controls in `tests/fixtures/m1/test_d90_sync.py`, `tests/fixtures/m1/test_d92_p14_provenance.py`, and `tests/fixtures/m1/test_v122_59_codex_obs_sync.py`.
- **Subprocess `PATH` setup:** Prepend the isolated supported tool directory (`--supported-dir`, containing a signed `claude` at 2.1.345 or later and a `codex` at 0.178.0 or later) alongside the isolated `python3` tool directory strictly on the child `PATH` passed to `run_pty` without mutating global/user `os.environ["PATH"]` or trust files.
- **Failed-row diagnostics (`tests/fixtures/m1/diagnostics.py`):** A case's HOME is disposable, so an A01 manual or restart-palette row that fails after launching appends `diag=hook[..];brain[..]` to its reason: hook `event:reason` counts and Brain launch, readiness-category and restore counts. Only allowlisted tokens are reported, anything else becomes `other`, and exception or exit suffixes keep their family alone. Covered by `tests/fixtures/m1/test_launch_diagnostics.py`.
- **Current-frame vt100 parser (`m2_screen`):** `examples/m2_screen.rs` (including `tests/fixtures/m1/screen.rs`) wraps the locked `vt100` crate over private pipes (`tests/fixtures/m1/frames.py::ScreenHelper`), enforcing monotonic sequence numbers and asserting only current visible terminal cells (erased split panes, overwritten titles, split UTF-8, and resizes). Build before real PTY runs with `cargo build --release --locked --example m2_screen` and test offline with `cargo test --profile fast-test --example m2_screen`.
- **Per-case executable provenance & exit normalization (`tests/fixtures/m1/exec_observer.py`):** Probes each case's effective live child executable path (preserving full `comm` from `ps` and resolving `{frontend}_cmd` when the child is a `node` launcher, deduplicating Codex's `node` wrapper once native `codex` spawns, and canonicalizing `ObservedExecEvent.tool` and `_resolve_native_realpath` via `canonical_tool_name`), recording realpath, native realpath, file identity (`dev`/`ino`/`size`/`mtime_ns`), and exact single-line 2s-bounded `--version`, and binds session records to live descendant frontend child `(pid, ppid)` sampled from the running `brain` process (never `os.getpid()` / wrapper PIDs or raw argv/secrets). On M1 rows using `stop_when`, `effective_session_exit_code(run)` remaps `-SIGTERM`/`-SIGHUP` to `0` only when `stopped_early=True`, `not timed_out`, and `run.frontend_children` carries at least one valid `(pid > 0, ppid > 0, pid != ppid, non-empty comm)` tuple; crashes, timeouts, and child-less signal exits stay non-zero, and M2 keeps strict raw `exit_code == 0` (no M2 driver uses `stop_when`).
- **Deterministic probe & provider holds (`launcher.py`, `providers.py`):** `CompiledFixtureLauncher.hold_next_probe(..., skip_version_help=True)` skips 2.0 s `ProbeStage::VersionHelp` probes across all three frontends so `P07` holds only the longer uncached probes cleanly below probe timeouts. `LoopbackProviderServer.hold_next_delivery(..., match_substring=...)` filters outbound delivery holds against rendered SMS/email bodies so SMS start notices pass untouched while `P12` holds only the committed `final-answer` in flight.
- **Scoped personal-home-path sanitization (`evidence.py`, `m1_evidence.py`, `m2_evidence.py`):** `evidence.has_disallowed_personal_home_path(row)` (enforced by `evidence.validate_row`, `validate_m1_row`, and `validate_m2_row`) exempts only single-line absolute string values in `executable`, `realpath`, and `native_realpath` inside dict elements of a list `observed_execs`, and rejects `/Users/` or `/home/` in `error`, `version`, `tool`, arbitrary extra keys, non-list `observed_execs`, or any non-exec field.
- **Rust Main readiness-queue unit tests:** `src/tui/app_brain/tests/manual_session/{requests,readiness_queue}.rs` and `src/tui/state/brain/pending.rs` verify prompted and promptless readiness gating across all three frontends (pre-turn-ready Claude/pi vs. first-turn-ready Codex with intra-loop readiness re-checks and deferred 90 s idle timeout), deterministic 90 s `TimedOut` and `ExitedBeforeReady` queue discard + `AbsentEvent` remedy + single exit settlement, close-while-awaiting-readiness generation fencing, Live-queue FIFO ordering, no-duplicate tick checks, and `Ready`-triggered transport uncertainty handling.
- **88-key M2 acceptance matrix & independent validator:**
  - `scripts/check_m2_sessions.py --brain target/release/brain --supported-dir <supported-tools-dir> --matrix all --results <outside-repo.jsonl>` (or `--row P01`..`P16`, or `--cases k1,k2` for targeted preflights) executes the 88 unique M2 keys across `P01`–`P16` (9+12+3+6+3+3+3+3+6+6+6+6+6+6+7+3 = 88).
  - `scripts/check_m2_sessions.py --validate <report.jsonl> --suite m1|m2 --revision <sha> --binary-sha256 <hex>` (all four flags required) independently validates both 56-key M1 and 88-key M2 JSONL reports equally, rejecting empty files, duplicate JSON keys, missing/unexpected keys, wrong Git SHA, invalid or mismatched 64-hex `binary_sha256`, non-positive elapsed times, copied phase lists lacking measured per-phase `subchecks`, probe-less or post-hoc session records with null or runner-matching `pid`/`ppid`, multiline or uncharacterized version strings, exec-count mismatches, missing `real_components`/`simulated_components`, missing `readiness_evidence`/trust/network/frame/delivery/cleanup evidence, missing too-old Codex probe on `P15` or too-old Claude probe on `P15` and `P16:claude`, same- or cross-frontend relabeling, duplicate healthy terminal deliveries, unauthorized network, trust mutations, raw argv/PTY fields, personal home paths outside verified `observed_execs` path fields, and leaked sentinels.
  - Offline mutation and harness verification: `cargo test --profile fast-test --test m1_harness`, `cargo test --profile fast-test --test m2_harness`, and `python3 -B -m unittest discover -s tests/fixtures/m1`.


### M3 Task 7 TUI integration

Owned fixtures attach the real `Ownership` handle to `AppContext`; neutral
fixtures explicitly use `None`. Simulated adapters cover each frontend's Main,
Additional and skill role/title, Main close/reopen/failure/quit, rename, actual
cross-workspace collision feedback, and refused launch after record loss. Runtime
tests cover registration, PID/start-time/live-lock identity, lost/damaged original
records, and rollback after later startup failure. Receiver coverage checks fresh
Email/SMS launch rows, recovery under its saved frontend, and the accepted D64
cleanup and FIFO behavior through actual app construction rather than injected
prepared controllers. Run TUI tests serially with isolated fixture homes so native
session evidence never uses a real profile. The task gate also runs construction,
module, aggregate, and dependency boundaries plus strict all-target Clippy.
Pending-rename regressions cancel an exact resumed conversation after its machine
claim and verify no spawn or unsettled owner remains. Successful resumed launches
for Claude, Codex, and pi publish the latest saved title through the normal TUI poll
and spawn path; active rename and close coverage remains shared by all frontends.

Task 7 whole-review regressions validate registration against malformed TUI rows,
unrecognized claim content, orphaned ownership rows,
missing claim tables or columns, and damaged claim keys without changing the
original file. Fresh Main and Email/SMS tests cover all three frontends, including
unknown native IDs. Prepared Main tests refuse unavailable storage and substituted
conversation identity. Controller grant-lock cases remove, corrupt, redirect, or
retarget exact claim evidence after `Spawning`; they assert no spawn or shutdown,
grant revocation, preserved foreign custody, and exact cleanup after restoration.
The `ownership::claim_storage_tests` cases check primary-key and index damage at
registration, unknown-ID claiming, and both forms of final spawn validation.
The operational matrix adds missing tables and indexes, invalid claim values,
orphaned claims or launches, and recorded conversations whose exact claim is
missing, renamed, moved, or under another frontend across snapshots, targeted reads,
maintenance, protection, and twelve mutation paths. Status, server registration, and
receiver worker tests use the same damage cases. Stop-boundary fixtures introduce
damage after a valid snapshot during a process probe, require no stop request or
database mutation, and use a zero-wait writer to verify probes run outside
transactions.
`ownership::identity_tests` keeps the file and the note but changes, removes,
repeats or adds to the ID inside the record. Every read and write of a connection
opened earlier must then report `Lost` and leave the file's bytes alone. One case
commits the loss from another connection while a claim waits for the lock, which a
check before the transaction would miss. Controls write the same ID again and
lose the note and the ID separately. The same losses are applied during every
guard-stop probe and the grant wait, and to status, receiver admission and an
interactive stop, which must still work. A TUI test holds an exclusive lock on the
database to prove that the UI's own check reads only files.
These cases use isolated short homes under `/tmp`; no provider is launched.
Historically, the partial F49 responsiveness fixtures gate a status reader and hold an exclusive
ownership writer while dispatching the next real search key. They cover stale
prepared-launch disposal for Claude, Codex, and pi, concurrent abandonment drains,
and final leave. Separate status controls require canceled successes and errors to
preserve later flashes and receiver intent, and coalesce repeated requests behind
one worker. Maintenance controls prove next-tick cancellation cleanup permits
another TUI to reuse the conversation before the periodic deadline, and a held
writer produces a one-second retry backoff. They wait for the worker's own result,
because a busy record ends it after SQLite's five-second wait, which takes about
12 seconds at low priority on macOS. Title/reservation and interactive spawn/close waits were outside
this first corrective unit.
The second F49 unit holds both a machine writer and a maintenance-owned record
mutex during a real rename followed by a search key, for all three frontends.
The reservation-release callback receives the same writer/key check, with a
separate newer reservation required to survive. Retry controls carry the original
nonce through failed transport shutdown and failed workspace finalization. Store
controls cover superseded intent after a writer wait, complete row/revision
comparison, newer preparations of the same instance, original-record restoration,
and ordered leave. Interactive spawn/close responsiveness was pending at that checkpoint.
The third partial F49 unit holds an exclusive writer or a maintenance-owned mutex
through actual Main, Additional and Skill close, bulk preserve-close, cleanup
polling and the next search key. It requires automatic settlement after release,
exact retained launch custody, no false readiness/close failure, and ordered quit
that waits for pending cleanup. Controller controls introduce contention after
transport exit for every role and distinguish lost/damaged records. Immediate
record tests preserve the previous timeout through success, error and unwind,
and retain pre/post authority and damaged-content checks. Receiver cleanup and
spawn/launch-error handoff responsiveness were outstanding at that checkpoint.
The fourth partial F49 unit exercises active Email/SMS cancellation and answer
cleanup for Claude, Codex and pi under both a held writer and maintenance-owned
mutex. Synthetic native bindings and delivery acknowledgments preserve the
normal frontend and independent-delivery contracts. Actual search keys must run
before the fixture releases the writer. Tests require exact claim, reply and
cleanup custody, automatic completion, a single original launch, and rejection
of a stale close against the next receiver. Further cases cover retained ordinary
launch failure, detached and tabbed recovery cleanup, ordinary process exit, and
pre-spawn recovery cleanup alongside an abandoned preparation. Final quit must
wait for cancellation and answer cleanup. Initial launch failure and replacement
handoffs, raw receiver removal, and final spawn waits were outside this unit.
The ordinary unstarted-receiver controls in
`receiver_ownership_pending/unstarted.rs` hold either the machine writer or the
maintenance record mutex while rejecting an actual probe or registration,
including registration and durable launch-preparation errors. Each runs Email
and SMS on every frontend and requires the next search key before releasing the
record. No controller has entered preparation or transport spawn. The checks
preserve unrelated abandoned-claim custody, one transport stop, exact registration
cleanup and the existing job state and retry count.
The historical attachment command-size failure was subsequently fixed and passed. Task 22 focused proof at 320f1f45 had no exclusions.

The Skill issued-spawn controls hold the ownership writer and separately the
maintenance record mutex while dispatching the actual next search key. Across
Claude, Codex and pi, they cover cancellation before transport entry, during
entry and with an unread result. They check Closing and duplicate prevention,
partial failure, panic, abandoned adoption, retained bundle and lease cleanup,
early completion, stale admissions and pre-runtime teardown. With a writer
still held, ordered quit must reject a late completion before joining the
worker. Retrying a failed stop must leave a replacement token and its tab
intact. These tests use synthetic transports, private fixture homes and the
real controller and ownership paths.

The ordinary receiver tests in `receiver_issued_spawn` run the actual probe,
preparation, final worker and receiver tick. They require the next search key
to arrive before a held record writer or mutex is released across fresh and
resumed Claude, Codex and pi launches for both channels. Separate controls
hold transport entry and unread results, change admission or authority,
advance claim and launch deadlines, and interrupt adoption. They check
registration and staged-file retention, cleanup-gated cancellation, failed
stop retries, worker panic, unrelated stale cleanup and ordered quit.
Single-tick fixtures wait for a finished worker before observing its result.
Asynchronous fixtures drive receiver ticks through adoption or cleanup.

`receiver_recovery_issued` holds the writer and mutex separately on actual
recovery ticks for Claude, Codex and pi across Email and SMS. The configured
default differs from the persisted frontend. Tests check the next key,
exact native resume, one launch and no original message replay. They exercise
Close before and after transport entry, unread results, claim renewal and
expiry, lost permissions, an ambiguous commit, stale admissions, a changed
PID, committed-answer precedence, failed stops and acknowledgement retries.
Worker panic, interrupted authorization, ordered quit and pre-runtime teardown
all require the same controller and registration to remain accounted for.

`receiver_active_cleanup` advances the clock after the restart scan and
requires the next key while a writer or the maintenance mutex holds the
ownership record. For Claude, Codex and pi on Email and SMS, it also covers
uncontended shutdown, a failed stop and Close, cursor repair, blocked input
and a tab with a different job or instance. A second database connection
reconciles accepted work after the scan or after observation validation.
The tests check successful and failed first stops, staged attachments,
artifact and acknowledgement retries, and exclusion of competing native
claims until the exact acknowledgement.

`manual_session::ownership::reopen_pending` exercises explicit Main opens
with and without a prompt across Claude, Codex and pi. It holds an exclusive
writer or maintenance's record mutex through the next search key, then
checks one replacement launch using its exact environment nonce. A second
fixture takes the writer during transport shutdown. Controls cover unchanged
focus intent, navigation away, superseded admissions, nonce mismatch, Close,
bulk close, quit, actual transport and workspace failures, and rejection of
later requests while Closing.
Its `grant_failure` cases combine a real workspace grant-boundary error with
both machine-writer and maintenance-mutex contention, on the initial open and
on a later drain after pure contention was accepted. An RAII guard overrides
only the fixture's database path and verifies the original database and
sidecar bytes after restoration. Every frontend must expose the error, retain
the exact cleanup identity, complete cleanup after restoration, and start no
replacement.

The `grant_contention` suites hold the lock that revoking a grant needs, at the
first revocation or from inside the transport's stop, which is just before the
second. `controller::tests::ownership::grant_contention` checks custody, the
single stop, a broken `state.db` that must be reported, and a quit that waits.
`close_responsiveness`, `reopen_pending::grant_contention` and
`receiver_issued_spawn::custody::grant_contention` repeat it through the App with
the next key, for Close, bulk close, a deferred Main open and receiver ticks.
`tab_exhaustion` covers an agent that finds no free tab. `HeldLock` frees the lock
after a second at most, so a stop that waits fails the test and cannot hang it.
The receiver suite also checks that an old launch is not queued again while its
revocation is still outstanding. The receiver architecture guard accepts each
private stop step only from its own caller and with that caller's mode.

`hook_between_tries` and `ticks_revoke_between_the_tries_of_a_waiting_start_hook`
run the real Start hook against a busy machine record. The grant must be gone
while the hook still waits, and the hook must then bind nothing.

`waiting_hooks` keeps the machine record busy for two seconds beside an idle
enabled receiver, with no hook, one real Stop, and four real Stops or Starts of
different tabs. It measures the slowest receiver tick and next key, and how often
a probe finds `state.db`'s writer taken. Every hook must hold its launch's turn
before and after the measurement, which shows that it waited throughout, and must
end normally once the record is free. The share of probes that find the writer
taken is the steadier signal: it depends less on scheduling than the slowest tick
does. Run it with `taskpolicy -c utility` before the test binary to see what a
process under an SSH login can see: macOS then stretches every short sleep.

### M3 Task 8 hook recovery

`tests/ownership_hooks.rs` runs the real Python hooks against temporary SQLite
databases and private lifecycle bundles. `test_pending_recovery.py` crashes
Start immediately before or after the workspace commit and removes the original
ownership record. Only the committed, currently authorized target can publish
completion, carrying the unchanged pending revision. Controls vary grant scope,
owner lock, target PID/instance, manual mapping, receiver registration, and
binding proof. Claude, Codex, pi, and ordinary/recovery email/SMS launches share
the recovery cases; skill bind-before-receipt crashes remain fail-closed.

`tests/fixtures/ownership/damage.json` holds named SQL changes that both the Rust
ownership tests and `test_damaged_record.py` apply: `integrity` damage that every
Rust boundary refuses, unreadable `rows` that a full Rust read refuses, and
`intact` variations (extra claims, no conversation yet, preparing, spawning,
reserved Main, abandoned) that both must accept. Add a case there, not in one
language. Each damaged case calls both hooks' claim, binding, and cleanup code
and compares the record byte for byte. Controller tests that delete or move a
claim require maintenance to refuse the record, and clean up only after the claim
is restored.

`test_damaged_record.py` also runs the hooks as processes with changed claim
indexes and primary keys and with a missing backing claim. Both hooks continue
only with an exact versioned receipt, refuse foreign or missing proof and new
IDs, and leave ownership bytes unchanged. A manual crash after receipt
publication but before binding and direct bind/cleanup cases verify that even
matching revision proof cannot mutate damaged storage. Existing receipt-order,
hook integration, receiver, frontend, and migration fixtures run
with these regressions. All fixture homes are isolated under `/tmp`.

`test_workspace_busy.py` holds a real competing `IMMEDIATE` or `EXCLUSIVE`
workspace transaction until Stop exits. Free and conflicting missed-Start IDs
cross all frontends with manual and ordinary/recovery email/SMS launches.
Only SQLite's busy wait is shortened. The turn is claimed or refused while
saved workspace rows and the original receipt stay unchanged, and no response
is published.

`test_busy_record.py` holds the machine record's writer from another process
while real Start and Stop hooks wait for it. Another process must then get
`state.db`'s writer or the skill's `grant.lock` within a short limit and revoke
the grant, after which the hook leaves the record, receipt and saved rows
unchanged. Cases cover the first claim, the final binding and Stop's protection,
with manual, skill and email/SMS launches on every frontend. Others change the
grant generation (for Start, and for Stop with and without its workspace),
registration or refusal between tries, overlap two hooks of one
launch (also between Start's two transactions), and keep the record busy to check
the total wait and final refusal. When a hook keeps a lock too long, the failure
names the case and the measured time.

`test_waiting_step.py` counts the tries of waiting Start and Stop hooks while a
writer, an exclusive writer or a reader keeps the machine record busy. Each must
make only its first try until the record is free, and a revoked hook must stop
waiting at once. The cases run together, so they share one wait. Another case gives
the hook a clock on which every sleep takes 40 ms, as macOS does to a low-priority
process. A try must end after one such sleep, whichever statement is blocked. The
clock is not real, so the load of the machine cannot decide the result.

`test_workspace_unavailable.py` extends the missed-Start outcomes to real
workspace-open failures and injected connection-setup errors, verifying the
connection closes before independent protection. `test_record_paths.py` checks
private immediate parents, symlink rejection, and parent permission changes
between open and machine commit; exact active fallback leaves the record bytes
unchanged.

`test_start_attempts.py` runs a later real Start after the older Start commits
workspace state. The older one takes no turn, so the attempt fence is tested on its
own. Newer refusals, same-ID receipts, claims, mappings, and receiver
registrations survive stale publication and compensation; changed grants revoke
publication. `test_refusal_race.py` interleaves an independent busy-workspace Stop
with Start's refusal removal using real file locks and explicit process signals.
`test_pi_settlement.py` loads the real pi adapter under Node and Bun and invokes
real Python hooks for successful empty-text turns, checking ownership protection,
no answers, and duplicate suppression across manual, skill, and receiver roles.

### M3 Task 10 recovery and maintenance

Focused state tests keep dead-PID session locks and receiver cleanup registrations
while ownership protects them. Worker tests use temporary ownership homes and
fixture guards to prove workspace-only stops, a machine-wide clear-only pass,
30-second scheduling, reconnect scheduling and one-time lost/damaged diagnostics.
Receipt tests cover every frontend, exact versioned identity, private-file checks,
manual receipt-before-bind recovery and stale skill bind-before-receipt recovery.
TUI tests hold startup recovery explicitly, exercise manual/skill and receiver
start gates, and retain pending ordinary/recovery preparations through record loss
and restoration. The post-recovery lock reap completes on a worker before starts.
The task gate runs focused state, agent and TUI tests, construction/aggregate/
dependency/module boundaries and strict all-target Clippy. The attachment command-size baseline exception was later resolved and was not excluded from Task 22 proof.
No live-provider matrix or full-suite gate is part of this task.

Task 11 refusal coverage uses temporary SQLite ownership records and simulated transports, without real providers. Split poll/application regressions atomically replace a refusal with the same payload across Main, Additional, Skill, Email, and SMS for every frontend. They require stale rejection without shutdown, a fresh judgment of the current report, and exactly one accepted shutdown. Removed-publication and changed-admission controls likewise preserve later judgment; existing gated and failed-shutdown cases retain cleanup custody. Controller tests validate the actual hook format and same-payload replacement safety. TUI cases check manual reopen, tab retention and close, skill close-only behavior, receiver exit, stale launches, record damage, and retained shutdown failures. A channel-gated transport proves shutdown waits run off the event loop while ownership and the exact admission remain held. All frontend-sensitive cases cover Claude, Codex, and pi.

Task 11 continuation regressions cover late restoration after admission replacement/removal, retained custody after failed cleanup, and quit during pending receiver refusal. Email and SMS both exercise normal exit and pending quit for every frontend. A disconnected judgment check must retry to a record-verified result. Quit-cancellation regressions hold a real absent-cleanup worker behind a SQLite writer and verify its registration and files survive, while the pending refused controller retains custody; delivery-boundary assertions also require cancellation of answer and start-notice workers. Verification remains focused: refusal, controller, receiver and TUI tests, shortcut and architecture boundaries, applicable hook/controller integration, and strict release all-target Clippy; the historical attachment exclusion was later resolved before Task 22.

### Live ownership tests

`tests/ownership_processes.rs` starts separate TUI processes on one record. A
helper process is the test binary itself, started again with the ignored test
`helper_process`. It registers a real live lock and a real TUI row, then does one
step per line of its input: claim, mark as spawning, start an agent below the
real `brain __agent-guard`, mark as stopping, or leave. Killing a helper is what
a crashed TUI looks like. An agent is a shell that says when it is up and then
sleeps. One kind ignores the hangup of its TUI, so that the next TUI has
something to stop.

The helper waits for that agent's readiness line before reporting a successful
start. This ensures a stubborn agent installed its signal handler before the
test kills its TUI. Helper replies and agent readiness use the same pipe reader:
it polls available bytes against an absolute deadline, including while a line
is incomplete or the harness prints unrelated lines. It needs no reader thread.
Readiness and the following process-state observation share one 20-second
deadline. A short pause between state observations only limits probe load, and
never establishes readiness. Timeout and closed-pipe failures name the wait;
ordinary fixture teardown then stops the owned helper and clears its temporary
home through the guards.

Five deadline regressions cover silent helper replies, silent agents, incomplete
lines at both sites, and continuous harness noise. They use 100 ms deadlines
and a two-second watchdog that stops and reaps only its own shell child before
joining the reader and asserting, so a broken reader cannot strand the test.

The status/release commands and the `ps` probe share a bounded command runner.
It spools stdout and stderr to anonymous temporary files, polls the owned child
for exit, and reads both streams within one absolute 20-second deadline. On
expiry it kills and reaps only that child. The subprocess regressions cover a
silent live child, an expired output-capture budget, and preservation of both
streams and a nonzero exit status; the silent fixture has a watchdog that can
release its stdin before reporting a broken wait.

A test ends only the helpers it holds. Agents end through their guard: with their
TUI, or when the test clears its own temporary home. A guard outlives every
process of its agent, and its command names that home, so no such command left
means that nothing was left behind.

| What must hold | Where |
| --- | --- |
| Competing claims | `one_of_two_processes_wins_each_conversation`: both orders, then 40 races |
| Late events | `late_writes_of_a_replaced_launch_change_nothing`. Late server requests in `tests/server_lifecycle/recovery.rs`. Late hook events in `tests/fixtures/ownership/{test_hooks,test_start_attempts}.py` |
| Switching conversations | `ownership::rotation_tests`, and `tests/fixtures/ownership/{test_receipts,test_pending_recovery}.py`, which end the hook between its steps |
| Lost record | `a_fresh_process_cannot_claim_after_the_record_was_lost`: the file deleted, replaced by its own copy, and gone with its folder, each with an owner, an uncertain launch, an open TUI and a new one. `a_lost_record_is_named_and_no_command_replaces_it`. In one process: `ownership::{witness_tests,lost_record_tests,identity_tests}` |
| Process identity | `ownership::{process_tests,decision_tests,evidence_tests}`: another process with the ID, the same second, an unreadable answer, no guard |
| The guard | `tests/agent_guard.rs` |
| Crash points | `a_killed_tui_keeps_exactly_what_cannot_be_proven`: killed while claimed, spawning, running and stopping |
| Restart of the computer | `a_restart_of_the_computer_frees_an_unprovable_claim`. The test renames the record and its note to another boot |
| Restart of the server | `two_tui_heartbeats_race_recovery_and_share_one_replacement_generation`: both TUIs are listed by one new server, which refuses late requests for the old one and keeps both leases |
| Order of a quit | `a_tui_that_ends_normally_leaves_nothing`, `a_quit_stops_its_agents_before_it_gives_up_the_lease_and_needs_no_server`, and the quit cases of `tests/server_lifecycle/recovery.rs` |
| Compatibility | `tests/live_updates/upgrade.rs`, `tests/startup_migration/live_ownership.rs`, and `control_protocol_v4_wire_fence_rejects_older_registers_and_allows_snapshot` |
| Read-only commands | `looking_and_refusing_leave_the_record_byte_for_byte` |
| Bounded synchronization | `helper::deadlines`: silent children, partial lines, and continuous noise cannot extend a wait |
| Bounded commands | `output::tests`: silent-child cleanup, output-capture deadlines, and stdout/stderr/exit-status preservation |

Run `cargo test --profile fast-test --test ownership_processes`, then repeat it
20 times with `TMPDIR` pointing to a fresh, private directory. Retain each run's
exit code and check that no process command still names that directory. The
suite has sixteen tests and one ignored entry point used only by its helpers.

Negative controls change one production guard at a time, require the named test
to fail, and restore the production file before proceeding:

| Temporary break | Test that must fail |
| --- | --- |
| Allow `store/claims.rs` to overwrite a competing claim on conflict | `one_of_two_processes_wins_each_conversation` |
| Treat `spawning` without a recorded process as stopped | `a_killed_tui_keeps_exactly_what_cannot_be_proven`, `a_restart_of_the_computer_frees_an_unprovable_claim`, `looking_and_refusing_leave_the_record_byte_for_byte` |
| Delete a launch without comparing its current revision | `late_writes_of_a_replaced_launch_change_nothing` |
| Recreate a missing record even though its note names the original | `a_fresh_process_cannot_claim_after_the_record_was_lost` |
| Report no record when a named record is missing during a read-only open | `a_lost_record_is_named_and_no_command_replaces_it` |
| Accept old server generations | `two_tui_heartbeats_race_recovery_and_share_one_replacement_generation` |

### M3 live ownership cases

The live ownership runner uses real Brain and Claude, Codex, and pi processes
in real terminals. Every case has its own private HOME, config, cache, and
workspace roots. Models, email, SMS, and the npm registry are simulated on
loopback; a macOS sandbox denies other outbound connections. Verify that denial
before starting a live run. These cases never use real provider accounts or
existing conversations.

All twelve rows are implemented. Development rows passed with simulated providers;
the whole milestone gate, including the M1, M2 and M3 matrices, remains pending.
The compatibility epoch is 5 and the shared control protocol is 4. The crash cases interrupt real processes.
Update and downgrade change only the disposable fixture home.

| Case | Frontends | Requirement |
| --- | --- | --- |
| O01 | All | Status and JSON show Main, Additional and Skill with the right TUI, frontend and ID. A planted secret appears nowhere. |
| O02 | Codex | A TUI with no tabs, opened through an alias, shows its receiver as idle. |
| O03 | All, email and SMS | Active and idle receivers differ in both status commands. |
| O04 | All | The same conversation in two workspaces: one opens, the other is refused. |
| O05 | All | A switch into an owned conversation is stopped and names its owner; reopening restores the previous conversation. The first tab receives later turns. |
| O06 | All | A new conversation updates only its tab and survives restart. |
| O07 | All | After a killed TUI leaves an agent alive, the next start stops exactly that agent and resumes. |
| O08 | pi | A launch killed during startup stays protected; release refuses and a new boot clears it. |
| O09 | All | Agents continue after server death; both TUIs return and a waiting job starts only after registration. |
| O10 | Claude | Three workspaces started together share one server. |
| O11 | Claude | Quitting one TUI leaves the other unaffected; the last ends the server, while a habits page keeps it. |
| O12 | Codex | An update beside a live 0.124.0 TUI waits and names it. Downgrade refuses while protected, then succeeds. |

Run the rows with a private supported-tools directory and a verified
0.124.0 compatibility binary. Use an installed Python with `zip(strict=True)`
and the `os.waitid` / `os.WNOWAIT` primitives the PTY driver requires:

```sh
cargo build --release --locked --example m2_screen
cargo build --profile fast-test --locked --bin brain
case_root="$(umask 077 && mktemp -d /tmp/m3.XXXXXX)"
TMPDIR="$case_root" python3 -B scripts/check_m3_ownership.py --brain target/fast-test/brain \
  --older-brain <evidence-dir>/brain-0.124 --supported-dir <supported-tools-dir> \
  --row O01 --results <evidence-dir>/o01.jsonl
```

Repeat with `--row O02`, `--row O03`, `--row O04`, `--row O05`,
`--row O06`, `--row O07`, `--row O08`, `--row O09`, `--row O10`,
`--row O11` and `--row O12`, each with a new report path. These rows contain
3, 1, 6, 3, 3, 3, 3, 1, 3, 1, 1 and 1 cases including O01. Use
`--cases O03:pi:email` to select just that case for a retry. The shared
scheduler records any bounded flake reruns. Reports retain measured
phase, executable, frame, readiness, trust, network, delivery, and cleanup
evidence. Cleanup may stop only held children, processes naming that case's
random directory, a guard's verified group, or the server naming its exact
generation. A recorded PID alone authorizes no signal.

Keep case homes under the short temporary root and reports in the separate
evidence directory. Nesting homes under a long evidence path can exceed the
macOS Unix-socket limit and prevent the shared server from starting.

The independent validator checks every required case and its evidence without
trusting `passed`. Once the complete 29-case matrix is implemented and run:

```sh
python3 -B scripts/check_m3_ownership.py --validate <complete-report.jsonl> \
  --revision <tested-commit> --binary-sha256 <tested-binary-sha256>
```

O01 pairs each fixture workspace UUID and terminal PID with the TUI ID in the
ownership record. The expected manual IDs come from saved mappings. The Skill
ID comes from the unique native transcript containing the simulated reply.
Both status commands must exit successfully and put each role, frontend and
full ID under its own TUI.

O03 holds one request while it checks both owners and activities in server
status, the JSON receiver listing and each workspace's plain receiver status.

O01 checks the planted secret, fixture key and turn markers across all Brain
logs and both stdout and stderr of the plain and JSON probes. It checks HOME
and the workspace roots in those same places. Brain 0.124.0 already logged
each workspace selection, its task and habit CSV locations and the shared
server's run-log location at startup.
Only one preexisting copy of each of those seven entries is exempt from the
path check. Any new copy during status inspection fails.

The validator requires integer frame counts and sequence numbers. A case
that reads no frames records zero for both. O01 reads the Skill reply from
the terminal, so both must be positive. O02, O03 and O09 must report checked
deliveries matching the expected answer count. Delivery and notice counts
must be nonnegative integers.

The 40 offline tests in `test_m3_cases.py`, `test_m3_window.py`,
`test_m3_looking.py`, `test_m3_live_state.py`, `test_m3_launcher.py`,
`test_m3_evidence.py` and `test_m3_refused_prompt.py` check selection, synchronization, private cleanup
attribution, PTY driving, hook snapshots, incorrect status reports and invalid
evidence, including non-integer ownership counts.
They run through the existing `m1_harness` suite. `m2_harness` also checks
the shared helpers.

O07 uses the compiled fixture launcher to stand in for an agent that survives
its TUI. Its real frontend runs in the same process group. The launcher ignores
hangup and remains only when the real child ends with its terminal closed.
Normal exit codes and probes pass through. Recovery must stop that guarded
group and resume the same conversation while another workspace retains its
exact TUI, claim, agent and saved mapping.

O08 and O12 use `BRAIN_TEST_SPAWN_GATE`, an opt-in Unix-socket test gate after
the controller commits `Spawning` and before any agent or grant is published.
Only a successfully recorded owned launch reaches it. Brain sends `ready` and
waits for one byte, with a single five-second connection and IO deadline.
Brain skips the gate by default. Missing, closed and silent peers cannot hold
startup indefinitely. The ordinary grant and ownership rechecks still follow
the gate. A scripted stream and monotonic clock verify that partial writes
and interrupted reads or writes cannot extend the deadline. Unit tests also
cover release, absent/unreachable/silent gates and actual owned, unowned
and refused controller launches.

The crash cases kill only a held TUI or a server verified by its private
generation. O09 holds server replacement while the active answer finishes and
the queued job stays unstarted, then checks that the same TUIs register with a
new generation before the second answer. O08 and O12 simulate a computer
restart by renaming only the fixture's record, witness note and guard directory
to another boot ID. No machine is restarted. O12 runs the verified 0.124.0
binary and the candidate directly. It never invokes the installer or replaces
an installed binary.

O12 checks that a refused downgrade names the exact release command and
preserves the protected owner rows and installed hooks. After the simulated
restart, rollback must remove both ownership directories, restore the original
hook bytes and let 0.124.0 resume the conversation. The snapshots compare
SHA-256 digests at ten workspace paths covering the four bridges, four
compatibility scripts and both frontend settings files. Private lifecycle
copies belong to individual launches and have a new path on each start.

O04 through O06 compare the saved tab mappings with the ownership record's
workspace UUID, TUI PID and ID, role, frontend, native ID and exact claim.
A running agent must also have its recorded process start, the expected guard
command and a held guard lock. In these cases and O10 and O11 the harness
remembers each verified guard's process group before quitting. If the guard
and ownership row disappear, any remaining group member still fails cleanup.
A remembered group alone never authorizes a signal.

O04 gives two workspaces the same native conversation. After the first
workspace quits, retry in the second must resume that exact ID and carry the
first turn into its next request. Codex uses one rollout across workspaces,
even when the two seed conversations start on different dates. On its native
resume screen the test checks that **Use current directory** is highlighted
before pressing Enter. It never selects an **Always** option or answers a
trust prompt. The trust check uses the original fixture baseline.

O05 checks that a refused switch preserves both saved tabs and stops only
the refused agent. The first agent retains its history. Codex can take the
Enter that follows typed words as part of a paste, so the case sends Enter
again only while the composer, the last `›` line of the panel, still holds the
prompt. A stopped tab takes Enter as reopen, so nothing is sent once the
refusal or the stopped panel shows. The case reads the reopened agent only
after Brain has recorded its start time, which follows `running` in a second
write. O06 checks that a new
conversation preserves Main's process and complete saved mapping while
releasing Additional's previous claim. Restart checks both exact saved tabs.

O10 starts three real terminals at a barrier and checks their individual
workspace, TUI and native-session associations against one logged, running
server generation. O11 checks the surviving TUI, agent, saved conversation,
and server generation after its neighbor quits. It observes registration
while the departing guard still lives, requires the final server process to
exit, and checks that a browser-only habits lease keeps that same generation
serving HTTP until `habits kill`.

**Reconciliation (2026-12-30):** The partial F49 paragraphs above describe their individual historical checkpoints, not current outstanding scope. Later accepted units cover interactive spawn and close, receiver cleanup, and issued handoffs. F64 fixtures cover guarded reaping after clearance, maintenance, manual preparation and refusal, including protected rows and workspace error feedback. The whole milestone gate and substantive re-review remain pending.
