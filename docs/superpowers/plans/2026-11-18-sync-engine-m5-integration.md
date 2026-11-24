# Sync Engine M5: Brain Integration Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Read sections 2 to 5 of [the master plan](2026-11-18-sync-engine.md) first. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A workspace bound to protocol 2 syncs through the new engine from every surface: commands, the TUI, task commands, the receiver, editors and setup. Nothing in Brain waits for a running sync or is refused because of one.

**Architecture:** `src/sync/v2/` is the only code that talks to the engine. A selector on the workspace's `sync` block routes each surface to the legacy engine or to v2. The runner is the hidden `brain sync __runner` command, started detached by whoever needs it. Every former user of the workspace sync lock asks one seam, `v2::quiet`, and gets "not needed" for a v2 workspace.

**Tech Stack:** clap, ratatui, signal-hook, the engine crate's `client` module.

**Budget:** 13 h. **Gate:** see the end of this file.

Until M6 adds the migration, a workspace is bound by hand in tests: `sync.protocol = 2` in its registry record.

Every unit follows the five steps stated at the top of the M1 plan. During a unit run `cargo test --lib sync::v2::` and the test files the unit names. Each unit updates the docs it lists in the same commit. The first commit of this milestone bumps the minor version.

**Legacy line references** below were read at commit `9262e96a`. If a line moved, find the function by name.

---

### M5.1: Selector, engine config, runner process and client

**Kind:** ordinary. **Unit review:** no. **Design:** 4.1, 4.7 (runner), 5 (binding), clarifications C8, C12, C13.

**Files:**
- Create: `src/sync/v2/{config,remote,client,runner,frontend}.rs`, `tests/sync_engine.rs`, `tests/sync_engine/support.rs`
- Modify: `src/sync/v2/mod.rs`, `src/sync/config.rs`, `src/sync/args.rs` (`EXCLUDES` becomes `pub(crate)`), `src/workspace/paths.rs`, `src/cli/sync.rs`, `src/command/sync.rs`
- Docs: `docs/architecture.md` (`sync/` section), `docs/data-model.md` ("Sync config"), `docs/config.md` (`sync` block)

**Port from:** `git show e687c22d:src/sync/worker/replica.rs` for reading a stable machine identity, and `git show e687c22d:src/sync/capture/policy.rs` (`size_limit`) for parsing `max_size`.

**Rules:**
- `SyncConfig` gains `protocol: Option<u32>` and `v2_path: Option<String>`, both defaulting to absent. `v2::Protocol::of(&SyncConfig)` is `V2` when `protocol == Some(2)`, otherwise `Legacy`. `v2::protocol_of_workspace(&WorkspaceContext)` reads the same block from the registry record.
- `WorkspacePaths::sync_v2_dir()` is `<cache>/sync-v2`.
- `v2::config::engine_config`:
  - `state_dir` is `sync_v2_dir()`.
  - `staging_dir` is `<state_dir>/staging` when it is on the same device as the root, otherwise `<root>/.brain-sync-staging`.
  - `hardware` is the machine identity: `IOPlatformUUID` from `ioreg` on macOS, `/etc/machine-id` on Linux, otherwise a UUID created once at `~/.cache/brain/machine-id`.
  - `excludes` is clarification C8, built from `sync::args::EXCLUDES` and `skill_outputs::DIRECTORIES` (each as `/<dir>/**`), then the user's `exclude`.
  - `max_size` parses the legacy way: binary multiples, `k`, `m`, `g`, `t`, `p` with optional `b`, `i` or `ib`.
  - `large_threshold` is 8 MiB.
- `v2::remote::daemon_spec` builds on `sync::remote::build_remote`. Plain: `fs = "<arg>/<v2_path>"`, `legacy_fs = "<arg>"`. Crypt: `fs = "BRAINCRYPT:<v2_path>"`, `legacy_fs = "BRAINCRYPT:"`. `v2_path` defaults to `brain-sync-v2`. `env` is the remote's `env`.
- **Runner process.** `brain sync __runner` is a hidden subcommand. It takes the election lock or exits 0 silently. It then starts the daemon, opens the engine with `v2::table::adapters`, starts the watcher when `sync.watch` is on, connects watcher overflow to a `Reconcile` request, installs `SIGTERM` and `SIGINT` flags with `signal-hook`, and calls `brain_sync::runner::run`. It writes to Brain's log and never to stdout.
- **Client.** `v2::client::submit(workspace, kind, &RequestArgs)` enqueues, then starts a runner when none is alive: `current_exe() --workspace <name> sync __runner`, with `BRAIN_WORKSPACE_ID` and `crate::workspace::STRICT_ENV=1`, null stdio and its own process group. That is the recipe of `sync::trigger::spawn_detached_sync`. `submit` never waits for the runner to appear. `v2::client::follow`, `stop` and `status` wrap the engine's client functions.
- `v2::frontend::Lease` wraps `client::hold_open`.
- `src/command/sync.rs::run` routes to `v2::command::run` when the workspace is v2. M5.2 fills that function. In this unit it handles only the hidden runner subcommand.
- As built: `submit` also starts a runner when the live one marked itself exiting (new engine call `client::runner_exiting`), and the runner command waits up to 5 s for such a runner to let go. The watcher's `skipped` is the engine's new public `SkipRules`, a non-file path matched as a directory, and an overflow records a `Reconcile` request. `run_startup_sync` (reached from workspace initialization, which every ordinary command runs) submits `Sync` for a v2 workspace and returns at once; initialization counts a v2 workspace as synced once `sync-v2/ledger.db` exists. The fixture user has a persona, so no bootstrap hint reaches stderr.

**Test harness** (`tests/sync_engine/support.rs`), modeled on `tests/sync_local/coordinator_join_sections/`:

```rust
pub struct World { /* tempdir, remote dir, shim dir */ }
pub struct Mac { pub home: PathBuf, pub config: PathBuf, pub root: PathBuf, pub state: PathBuf }
impl World {
    pub fn new() -> Option<Self>;                       // None, with the skip line, when rclone is missing
    pub fn mac(&self, name: &str) -> Mac;               // registry with a v2 sync block, manifest, users, task store
    pub fn brain(&self, mac: &Mac, args: &[&str]) -> std::process::Output;
    pub fn brain_with(&self, mac: &Mac, env: &[(&str, &str)], args: &[&str]) -> std::process::Output;
    pub fn wait_until(&self, what: &str, done: impl FnMut() -> bool);   // 30 s limit, panics with `what`
}
impl Drop for World { /* stop every runner with brain_sync::client::stop_runner, then remove the tree */ }
```

- `brain` sets `HOME`, `XDG_CONFIG_HOME`, `NO_COLOR=1`, `REMOTE_ROOT`, `REAL_RCLONE` and `PATH=<shim dir>:$PATH`. The runner and its daemon inherit them.
- The `rclone` shim turns the `BRAIN` remote into an alias for a local directory, so no test hook is needed in production code:

```sh
#!/bin/sh
export RCLONE_CONFIG_BRAIN_TYPE=alias
export RCLONE_CONFIG_BRAIN_REMOTE="$REMOTE_ROOT"
unset RCLONE_CONFIG_BRAIN_ACCOUNT RCLONE_CONFIG_BRAIN_KEY
exec "$REAL_RCLONE" "$@"
```

- A test holds a transfer in flight by passing `RCLONE_BWLIMIT=4k` to the invocation that starts the runner and syncing a 4 MB file.

**Tests:**

| Test | Asserts |
| --- | --- |
| `v2::tests::protocol_is_v2_only_for_2` | Absent, 1 and 3 are legacy |
| `v2::config::tests::excludes_are_exactly_the_documented_list` | Compared with a literal list. The four removed legacy patterns are absent. |
| `v2::config::tests::staging_follows_the_device_rule` | With an injected device lookup |
| `v2::config::tests::max_size_parses_like_legacy` | `100M`, `1.5g`, `2kib`, empty, and an invalid unit |
| `v2::remote::tests::fs_strings_for_plain_and_crypt` | |
| `v2::client::tests::the_runner_is_spawned_with_the_documented_command_line` | Through an injected spawner, as `trigger.rs` tests do |
| `sync_engine::a_v2_workspace_publishes_through_the_runner` | Write a note, run the binary with a task command, wait until the remote directory holds a head and the note's object |
| `sync_engine::a_second_runner_exits_silently` | |

**Commit:** `feat(sync): route protocol 2 workspaces to the new engine`

---

### M5.2: `brain sync`, status, repair and check

**Kind:** ordinary. **Unit review:** no. **Design:** 4.10, 4.12 ("what still waits"), Appendix B.

**Files:**
- Create: `src/sync/v2/command/{mod,sync,status,repair,check}.rs`, `src/sync/v2/status.rs`, `crates/brain-sync/src/repair.rs`, `tests/sync_engine/commands.rs`
- Modify: `src/cli/sync.rs` (`--confirm-deletes`), the dispatch of `brain check`, `crates/brain-sync/src/runner/mod.rs`
- Docs: `docs/features.md` ("`brain sync`", "`brain check`", "What `brain sync` reports"), `docs/config.md` ("The `brain sync` command"), `docs/integrations.md` (the rclone handoff section gains a v2 subsection)

**Rules:**
- `brain sync` submits `Sync` and follows it. It never becomes the runner (clarification C15). It prints one themed line as each phase begins: checking local changes, uploading (count and size), checking the remote, applying (count), then a summary: published, applied, not syncing (pending), conflicts. During a long transfer it prints progress at most every 10 s.
- `--push` submits `Publish`. `--pull` submits `Discover`. `--if-idle` submits and returns at once without following. `--confirm-deletes` sets the flag in the request.
- Exit status 0 when the request is done. When a pass fails: print the error and that the runner keeps retrying in the background, and exit 1. Interrupting the command stops the watching only.
- `brain sync status` prints: protocol, whether a runner is alive, phase, time since the last check, publish and apply, revisions waiting, each pending row with its reason (first 10, then a count), protected paths, conflicts with the command to review them, and transfers in flight. It is read-only: no runner is started and no file created.
- `brain sync repair`, and the hidden `init`, submit `Repair` and follow it. The runner does a reconcile capture and then the remote check, one direct call per step so the loop never stalls:
  1. For each stream under `heads/`: list `logs/<stream>` and check the segments cover 1 to `last_seq`.
  2. Compare the engine's own head with `own_segments` and rewrite the head when it is behind.
  3. For each current winner with a blob value: check the object exists, listing `objects/<aa>` once per prefix. A missing object whose bytes are on this Mac is staged and uploaded again. Others are reported.
- `brain check` prints what would publish (paths whose `lstat` differs from the index, and tracked paths that are gone) and what would apply (targets whose winner differs from the disk value), from a read-only ledger and a stat-only scan. It records nothing, starts nothing, and names the time of the last check.
- Every command also accepts its values as flags and narrates long work (see `AGENTS.md`).

**Tests** (`tests/sync_engine/commands.rs` unless noted):

| Test | Asserts |
| --- | --- |
| `sync_narrates_phases_and_exits_zero` | The phase lines appear in order on stderr and stdout is empty |
| `if_idle_returns_before_the_work_is_done` | With a throttled transfer, the command has exited while status shows the transfer |
| `push_does_not_apply_and_pull_does_not_publish` | As built: the runner checks the remote on its own schedule, so a push cannot be shown never to apply. With the watcher off and a warm runner, `--pull` leaves a local edit unpublished and narrates no local phase; `--push` publishes it, narrates no remote phase, and records a `publish` request |
| `a_failed_sync_exits_one_and_keeps_retrying` | Point `REMOTE_ROOT` at an unwritable directory, then fix it: the change arrives with no further command |
| `status_is_read_only` | On a fresh Mac the cache directory is unchanged and no runner exists afterwards |
| `status_lists_pending_paths_with_reasons` | An unreadable file and an invalid `tasks.csv` |
| `confirm_deletes_releases_a_held_mass_delete` | |
| `repair_reuploads_an_object_that_went_missing` | Delete one object from the remote directory, run repair, the object is back |
| `repair_reports_an_object_nobody_has` | |
| `check_previews_without_changing_anything` | Ledger bytes and remote directory unchanged |
| `v2::status::tests::status_text_for_each_phase` | Pure rendering with `Theme::dark(false)` |

- As built: the summary counts revisions published and files applied (`status.last_pass`, written by the runner per pass), and phase lines appear only for phases the follower sees and the request asked for, always in pass order. `brain check` reads through the new engine module `preview.rs` and `Ledger::open_read_only`. `status_is_read_only` compares the cache after a first status, since the first command on a Mac sets up Brain's own state. The M4 backlog item "a discover failure fails the whole pass" is fixed here (engine `discover_error`, runner poll-only backoff, `crates/brain-sync/tests/discover_failure.rs`).

**Commit:** `feat(sync): serve the sync commands from the new engine`

---

### M5.3: Conflict commands and the sync skill

**Kind:** ordinary. **Unit review:** no. **Design:** 4.10 (conflicts, restore, dismiss), Appendix B.

**Files:**
- Create: `src/sync/v2/command/conflicts.rs`
- Modify: `src/cli/sync.rs`, `crates/brain-sync/src/client.rs` and `runner/mod.rs` (`RequestKind::Restore`, `RequestKind::Dismiss`, with the target and revision in `args`), `skills/brain-sync/SKILL.md`, `skills/second-brain/SKILL.md`, `tests/sync_engine/commands.rs`
- Docs: `docs/features.md`, `docs/data-model.md` ("Conflict grouping + `conflicts --json`"), `docs/decisions.md` (new entry: newest wins, the loser is restorable, no conflict files)

**Rules:**
- Restore and dismiss are requests served by the runner, so only one process writes revisions.
- `brain sync conflicts` lists each conflict: path, and for a cell its row and field or key; the current version with its time and Mac; each restorable version.
- `brain sync conflicts --json` prints:

```json
{"version":2,"conflicts":[{"path":"notes/a.md","target":{"file":"notes/a.md"},
  "winner":{"revision":"<id>","replica":"<uuid>","at":1763500000000,"deleted":false},
  "losers":[{"revision":"<id>","replica":"<uuid>","at":1763499990000,"deleted":false}]}]}
```

  A cell's winner and losers also carry `"text"`.
- `brain sync restore <path> [--revision <id>] [--row <key> --field <name>] [--key <name>]`. With one loser the revision may be omitted. With values missing on a terminal it opens a guided picker: choose the conflict, choose the version, confirm. Without a terminal it fails and names the flags.
- `brain sync conflicts --dismiss [<path>]` and `--dismiss --all`.
- `brain sync resolve` is the guided entry: it walks each conflict and offers restore or dismiss. With paths as arguments it dismisses those.
- The bundled skills branch on the JSON `version`: 2 uses `restore` and `--dismiss`, anything else keeps the legacy steps. Skill text stays free of extension-specific content.

**Tests:**

| Test | Asserts |
| --- | --- |
| `conflicts_json_has_version_2_and_both_versions` | Two Macs edit one note offline, then sync |
| `restore_makes_the_loser_current_on_both_macs` | |
| `dismiss_clears_the_conflict_on_both_macs` | |
| `restore_without_a_terminal_and_without_a_revision_names_the_flags` | When there are two losers |
| `a_task_field_conflict_is_listed_with_row_and_field` | |
| `tests/bundled_skill_commands.rs` and `tests/skill_command_examples.rs` | Still pass with the new commands in the skill text |

- As built: `RequestKind::Restore` and `Dismiss` and their `args` already existed (M4.2), so the engine gained only the read-only `client::conflicts`, which returns a `ConflictList` with the reading ledger's replica (`crates/brain-sync/tests/conflicts.rs`). The command is a directory, `src/sync/v2/command/conflicts/{mod,select,view,guide}.rs`, with pure selection and rendering. The binary tests live in `tests/sync_engine/conflicts.rs`, since `commands.rs` was near the file budget. A path alone means every conflict of the path; `--row`, `--row --field` and `--key` name one cell. `--revision` takes a unique prefix, and the listing shows 12 digits. `restore` with no path fails without a terminal even when only one conflict is open. After the requests are served, each command follows one `Sync`, so it returns with the chosen version on disk and published, then prints the conflicts left. `resolve <path>…` dismisses every conflict of each path and refuses a path with none before recording anything. A legacy workspace refuses `restore` and the new `conflicts` options with a pointer to `brain sync resolve`; milestone review fix: `conflicts <path>` (listing one conflict) is refused with its own reason and a pointer to the whole listing (`command::sync::legacy_conflicts_refusal`).

**Commit:** `feat(sync): review, restore and dismiss conflicts from the CLI`

---

### M5.4: TUI wiring

**Kind:** ordinary. **Unit review:** no. **Design:** 4.10 (TUI row), Appendix B (startup pull, periodic pull, triage nudge).

**Files:**
- Modify: `src/tui/runtime/builder.rs` (`start_sync_services`), `src/tui/runtime/shutdown.rs`, `src/tui/app_sync.rs` (`tick_sync_status`), `src/tui/state/services.rs`, `src/tui/app_actions/global.rs` (`run_sync_now`, the status overlay), `src/tui/app_actions/triage.rs` (`tick_triage_gate`), `src/tui/action/global.rs`, `src/tui/palette/command/{catalog,naming}.rs`, `src/tui/draw/draw_sync_log.rs`
- Create: `src/tui/sync_conflicts/{mod,model,draw}.rs`
- Docs: `docs/features.md`, `docs/keybindings.md`, `docs/architecture.md`, `docs/decisions.md` (the two triage-nudge entries)

**Not ported:** the archived `src/tui/app_sync/prepared*` thread and mailboxes. Status is a sub-millisecond read-only query and `submit` never waits, so the UI thread calls them directly.

**Rules.** For a v2 workspace:
- **Start.** `start_sync_services` takes a `v2::frontend::Lease` and submits one `Discover`. It starts no legacy watcher, no periodic puller and no startup pull. The runner owns those jobs.
- **Stop.** Shutdown drops the lease. It starts nothing and waits for nothing.
- **Footer.** `tick_sync_status` reads `v2::client::status` at most every 500 ms and shows, through the existing status slots:
  - while a pass runs: `↻ syncing: <phase text>`, with a count or size when known;
  - in backoff: a warning with the short error;
  - a persistent warning while conflicts exist: `<n> sync conflicts`, and while paths are pending: `<n> files not syncing`.
  - Idle with nothing to report shows nothing.
- **Reload.** Tasks reload when `apply_generation` rises. This replaces the journal ID check.
- **Triage nudge.** The gate opens when a check finished after the TUI started and nothing is waiting to apply, or after 5 s, whichever is first.
- **Palette.** "Sync brain now" submits `Sync`. "Show sync status" opens the existing overlay with the v2 status text. New command "Review sync conflicts" opens a captive overlay that lists conflicts and lets the user restore a version or dismiss, through the same requests as M5.3. The new command is in the catalog in every context (see the palette rules in `AGENTS.md`).
- Each decision is a pure function with a table test: footer text from a `Status`, reload from two generations, gate from times and a `Status`.
- Legacy workspaces behave exactly as before.

**Tests:**

| Test | Asserts |
| --- | --- |
| `footer_text_for_each_status` | Table: idle, each phase, backoff, conflicts, pending, and combinations |
| `tasks_reload_when_the_apply_generation_rises` | |
| `the_triage_gate_opens_after_a_fresh_check_or_five_seconds` | |
| `start_takes_a_lease_and_submits_one_discover` | With a fake sync service in `AppServices` |
| `shutdown_starts_no_sync` | |
| `sync_now_submits_a_sync_request` | |
| `the_conflict_overlay_lists_and_resolves` | Model test: keys move, restore and dismiss produce the right request |
| Existing palette guard tests | The catalog, naming and shortcut-parity tests pass with the new row |

- As built: the engine seam is `src/tui/sync_engine/` (`SyncEngine` trait and `SystemSyncEngine` in `mod.rs`, the app's v2 actions in `app.rs`, the pure `footer`, `reload_due` and `triage_gate_open` in `view.rs`), held by `AppServices` (`src/tui/state/services/sync_engine.rs`) and swapped for a fake in `src/tui/app_brain/tests/sync_engine.rs`. The sync-log modal is `src/tui/draw_sync_log.rs`. Backoff, conflicts and pending paths share the standing-warning slot (`⚠ … · …`), shown before the receiver's phone warning; paths protected in an editor are not counted as not syncing. The triage gate gained a basis (`TriageGateBasis::Journal` for legacy, `Engine` for v2) and reuses the legacy post-sync refresh. The new shutdown stage is `ReleaseSyncLease`. A conflict choice submits the M5.3 `Choice::request` and then a `Sync`, and does not wait; the overlay closes when no conflict is left, and on a legacy workspace the row flashes a pointer to `brain sync resolve`. The new command has no shortcut, so the shortcut table gained no row. The overlay is tested at the model and `App` level, not in a PTY. Milestone review fix: a held lease does not keep a crashed runner alive, so each status read also checks for a dead runner; when none is alive and the outbox is not empty or the task tables' modification times moved, the TUI submits one `Sync` (naming the tables after an edit) at most every 30 s (`view::restart_due`, `RESTART_EVERY`), and the footer warns `sync stopped with <n> changes waiting`. The bookkeeping lives in `SyncEngineService`. `command::conflicts`, its `select` and `view` became public for the overlay. Milestone review fix: a choice carries the winner it was made against (`select::Choice::{Restore, Dismiss}` struct variants, `RequestArgs::winner`, engine `restore_seen`/`dismiss_seen`), and the runner refuses it when the conflict closed or the winner changed; `restore` and `conflicts --dismiss` take an optional `--winner <id>` checked against their own listing (`select::reviewed`), and the skill passes the winner it reviewed. The overlay no longer flashes success on submit: it holds the request id, says the choice waits for the runner, reads the outcome on each status tick (`SyncEngine::outcome`, Brain's `v2::client::outcome`) and drops the conflict or shows the refusal and re-reads the list; it scrolls with the selection (`model::scroll_offset`). The overlay's App tests moved to `src/tui/app_brain/tests/sync_conflicts.rs`.

**Commit:** `feat(sync): show and drive the new engine from the TUI`

---

### M5.5: Task command hints

**Kind:** ordinary. **Unit review:** no. **Design:** 4 (diagram), 7 (overhead of a task command), clarification C6.

**Files:**
- Create: `src/command/tasks/sync_hint.rs`
- Modify: `src/command/tasks.rs`, `src/command/backlog.rs`, and the habits command dispatch
- Docs: `docs/architecture.md` (how a task change reaches the remote)

**Rules:**
- After a task, backlog or habit command finishes for a v2 workspace, call `sync_hint::after_command`, which submits `Publish` with the paths `tasks/tasks.csv` and `tasks/habits.csv`.
- A failure to submit is logged and never changes the command's result or exit status.
- The command makes no network call and never waits for the runner or the daemon.
- Legacy workspaces keep relying on the legacy watcher.

**Tests:**

| Test | Asserts |
| --- | --- |
| `sync_hint::tests::the_hint_names_both_tables` | |
| `sync_hint::tests::a_submit_failure_does_not_fail_the_command` | With an injected failing submitter |
| `sync_engine::task_hints::a_task_command_returns_while_the_daemon_is_still_starting` | `REAL_RCLONE` points at a script that, the first time it runs, sleeps 6 s and then leaves a marker file before running rclone. `brain tasks add` has exited before the script's marker file appears. Later the task reaches the other Mac with no further command. |

- As built: the test sleeps 6 s, not 20 s, because the daemon must answer within 10 s (`RcloneDaemon::start`); a 20 s sleep fails the runner's first start and the script is killed before it leaves its marker. The ordering assertion is unchanged. The test lives in `tests/sync_engine/task_hints.rs`, since `commands.rs` is near the file budget. The hinting commands are those that may write a table: `brain tasks complete|add|set|remove|defer|touch|assign`, `lint --fix`, `streak mark|unmark`, `brain backlog park|restore|purge|dedupe` without `--dry-run`, and `brain habits revive|skip|defer|cleanup|complete-managed-triage`; a command that failed still hints, since it may have written. On first contact the startup `Sync` and the hint both run in one invocation; `v2::client::submit` now starts no second runner for a state directory it started one for less than 5 s ago, so they share one runner (`client::tests::two_submits_from_one_process_start_one_runner`).

**Commit:** `feat(sync): hint the task tables after task commands`

---

### M5.6: Nothing takes the sync lock

**Kind:** ordinary. **Unit review:** yes (locking, agent launch). **Design:** D10, 4.12, Appendix B.

**Files:**
- Create: `src/sync/v2/quiet.rs`, `src/sync/v2/hooks.rs`, `tests/sync_never_blocks.rs`
- Modify: `src/skills/install_transaction/identity.rs`, `src/skills/generation.rs`, `src/skills/reconcile.rs`, `src/startup_migration/receive.rs`, `src/tui/app_skill_session/lifecycle.rs`, `src/share/workflow.rs`, `src/sync/v2/runner.rs`
- Docs: `docs/features.md` ("Complete package repair after sync"), `docs/architecture.md`, `docs/decisions.md` (new entry: sync is a background service, not a mode)

**Rules:**
- `v2::quiet::needs_quiet(&WorkspaceContext) -> bool` is true only for a legacy workspace. It is the one question the rest of Brain may ask about sync and locks.
- `InstallIdentity`, for a workspace that does not need quiet:
  - `acquire_sync` returns a hold that owns nothing. Its return type becomes an enum with a legacy variant holding the guard and an empty variant.
  - `sync_active` returns false, `receive_phase` returns `None`, `clear_receive` does nothing.
  - These three never read the legacy lock file or the legacy journal.
- With that one change the callers need no edits and stop waiting: `skills/generation.rs` (`prepare_launch`, `render_capabilities`), `skills/install.rs` (`sync_identity`), `skills/reconcile.rs` and `reconcile/{lock,current}.rs`, `startup_migration/skill_refresh.rs`, `skill_refresh/recovery.rs`, `task_deletion_skills.rs`.
- `prepare_launch`, for a workspace that does not need quiet: when the skills install lock is busy, wait for it with the bounded wait `skills/reconcile/lock.rs` already has, instead of failing. That lock is only ever held for local work.
- `startup_migration::receive::recover_pull` returns `Ok(false)` for such a workspace before it touches a lock.
- `tick_skill_sessions` starts pending skill sessions at once when the workspace does not need quiet.
- `share::workflow::run_with` takes no sync lock for such a workspace.
- **Applied paths.** The runner's `on_applied` callback goes to `v2::hooks`. Paths are collected, and when a pass settles the hook runs once, on its own thread so the runner loop never waits:
  - if any applied path is one the skills pipeline reads as a source, run the same reconciliation `skills::reconcile::after_receive` performs, under the skills install lock only;
  - nothing else. The TUI reloads tasks from `apply_generation`.
- `AgentError::WorkspaceSyncBusy` and `WorkspaceSyncInterrupted` stay for legacy workspaces and are removed in M8.

**Guard test** (`tests/sync_never_blocks.rs`), a text scan of `src/` in the style of `tests/agent_registry_boundary.rs`:
1. Outside `src/sync/`, no file contains `runner.lock`, `RunnerLock`, `runner::election` or `election::try_lock`.
2. Outside `src/sync/`, the strings `sync::lock::`, `acquire_sync`, `sync_active(` and `receive_phase(` appear only in an allow-list of files written into the test. The list is the legacy call sites as of this unit. M8 empties it.

**Behavior tests.** Each builds a v2 workspace fixture and holds the legacy `sync.lock` with `sync::lock::try_acquire` for the whole test, and writes a `receiving` row into the legacy journal:

| Test | Asserts |
| --- | --- |
| `prepare_launch_succeeds_while_the_legacy_lock_is_held` | |
| `render_capabilities_succeeds_while_the_legacy_lock_is_held` | |
| `skills_sync_succeeds_while_the_legacy_lock_is_held` | `install::sync_identity` |
| `startup_refresh_does_not_wait` | The "Waiting for another workspace sync" line is never printed |
| `an_interrupted_legacy_receive_does_not_block_a_v2_workspace` | |
| `recover_pull_does_nothing_for_v2` | |
| `pending_skill_sessions_start_at_once` | |
| `share_does_not_take_the_sync_lock` | With the fake share backend |
| `a_busy_install_lock_delays_a_launch_but_never_refuses_it` | Hold `install.lock` on another thread for 300 ms: the launch succeeds |
| `applied_skill_sources_trigger_one_reconciliation_per_pass` | With a fake reconciler |
| `applied_ordinary_paths_trigger_none` | |
| `a_legacy_workspace_still_gets_sync_busy` | The legacy behavior is unchanged |

- As built: a pass "settles" through the new engine callback `Engine::on_settled` (contract 5.8), called after each settled step; `v2::hooks` sends both callbacks to its own thread, and a skill source is a file under `.config/extensions/` or `.config/plugins/` (the directories `skills::reconcile::sources` names). `InstallIdentity` carries the `needs_quiet` answer: `workspace(ctx)` asks `needs_quiet`, the new `registered_record(record, cache)` asks `needs_quiet_record`, and `sandbox` asks the matching record; `acquire_sync` returns `SyncHold::{Legacy, Empty}`. So the three record-based callers (`skills/reconcile.rs::refresh_record`, `startup_migration/skill_refresh.rs`, `task_deletion_skills.rs`) changed one line each to `registered_record`. `render_capabilities` waits for the install lock like `prepare_launch`, since both are part of the launch; the wait is `reconcile::acquire_for_launch`, which logs instead of printing because a launch may run inside the TUI. `share` asks `needs_quiet_for` on the `sync` block it already loaded. `recover_pull` asks through `interrupted(record, paths)`, tested directly, since the rest of it runs startup migrations against the real home. In unit tests `needs_quiet` never reads the machine registry: `quiet::testing::bind_v2(&workspace)` binds a workspace by its root (TUI fixtures share one workspace ID), and `hold_legacy_sync` takes the legacy lock and writes the `receiving` row. The behavior tests live beside the code they reach: `src/agent/generation_tests/quiet.rs` (launch, render, skills sync, interrupted receive, busy install lock, legacy `WorkspaceSyncBusy`), `src/skills/reconcile/lock_tests.rs` (`startup_refresh_does_not_wait`), `src/startup_migration/receive.rs`, `src/share/workflow_tests.rs`, `src/tui/app_brain/tests/skill_session/quiet.rs` and `src/sync/v2/hooks.rs`. The guard test requires the allow-list to equal the files found, so a removed legacy call site must leave the list too.
- As built (review fix): the due render is durable. The `on_applied` callback writes `<sync-v2>/skills-render.pending` when a skill source is applied; the hook renames it to `.running` while it renders, removes it on success and restores it on failure, so a failed render runs again on the next settled pass; a new runner renders at start when the previous one left either mark. The engine reports installs that crash recovery finished in the next step's applied paths (contract 5.8, `crates/brain-sync/tests/recovered_applied.rs`). `Hooks::spawn` takes the state directory; the runner creates it before the engine, and dropping it sends a stop event instead of waiting for the channel to close. The guard test now reads brace imports and module imports: `brain_sync::runner::{try_lock, owner, LOCK_FILE, RunnerLock}` and `runner::try_lock`/`owner` outside `src/sync/`, and `use crate::sync::lock;` or `crate::sync::{lock, …}` outside the allow-list. Not covered: a crash after an install commits and before the step's `on_applied` runs reports nothing (backlog). Milestone review fix: `Hooks::install` takes the hook by value and the engine's `on_settled` callback owns it, so the runner loop, which drops the engine before it releases the election lock, stops the hook (waiting for a render already running) before a new runner can take the lock and `restore` the mark.

**Commit:** `feat(sync): stop every Brain surface from waiting on sync`

---

### M5.7: Receiver

**Kind:** ordinary. **Unit review:** no. **Design:** 4.10 (receiver row), 4.12, 7 (receiver budget).

**Files:**
- Modify: `src/tui/app_sync.rs` (`execute_receiver_sync_freshness_effect`), `src/tui/receiver/runtime/sync.rs`, `src/server/reply/receipt.rs`, `src/tui/app_brain/receiver/answer_cleanup.rs`
- Docs: `docs/features.md` (receiver), `docs/integrations.md` ("Auto-sync triggers")

**Rules.** For a v2 workspace:
- **Freshness.** On the first call for a claimed run: submit `Discover` and note the time and the status's `last_check_ms`. The effect is pending until `last_check_ms` has advanced and the phase is no longer applying, or until 3 s have passed since the request. Then it completes. It shows no flash and logs one line. A failure to submit completes at once.
- The decision is a pure function of the two times, the noted check time and a `Status`.
- **Reply.** `sms_receipt` always chooses the "queued" text. The "re-syncing" text is unreachable.
- **Completion.** Answer cleanup submits `Publish` with no paths. A failure is logged and does not defer the cleanup.
- Legacy workspaces keep the gate, the two-hour rule and the reply as they are.

**Tests:**

| Test | Asserts |
| --- | --- |
| `receiver_freshness_table` | Pending before the check advances, complete after, complete at 3 s regardless, complete on submit failure |
| `the_first_call_submits_exactly_one_discover` | |
| `the_receipt_never_mentions_sync_for_v2` | Even with a legacy `current.json` that says a sync is running |
| `cleanup_submits_a_publish_and_survives_its_failure` | |
| `a_legacy_workspace_keeps_the_old_gate` | |

- As built: "v2" in the TUI is `AppServices::sync_engine_bound`, as in M5.4. Dispatch calls the new `execute_receiver_freshness_effect(job)`, which runs the v2 effect (`src/tui/sync_engine/receiver.rs`) when bound and the unchanged legacy `execute_receiver_sync_freshness_effect` otherwise. The noted request (`EngineFreshnessRequest` in `ReceiverRuntime`) is keyed by job, so a run claimed after an abandoned one asks again. The pure `engine_freshness(requested_at, now, seen_check_ms, Option<&Status>)` treats an unreadable status as no check, so it waits for the limit; the submit-failure row of `receiver_freshness_table` is the App test `a_failed_discover_request_starts_the_run_at_once`, since the pure function sees no submit. Two more App tests cover the 3 s limit while applying and the full path to launch (`src/tui/app_brain/tests/receiver_sync_engine.rs`). The receipt decision is `receipt_mentions_sync(command, job_id)`, tested with a real registry and a `current.json` naming the live test process. Before this unit, a separate commit fixed the `sync_narrates_phases_and_exits_zero` flake as a product defect: `brain sync` printed `status.last_pass`, which a hint-started pass right after overwrote; the runner now stores each served request's counts in `requests.counts` (ledger schema step 9) and `brain sync` reads them with `client::served_counts` (contracts 5.4 and 5.10).

**Commit:** `feat(sync): start receiver work on local state within three seconds`

---

### M5.8: Editor protection

**Kind:** ordinary. **Unit review:** no. **Design:** 4.9, 4.10 (protect, unprotect).

**Files:**
- Create: `crates/brain-sync/src/lease.rs`, `crates/brain-sync/src/ledger/leases.rs`, `src/sync/v2/lease.rs`, `src/sync/v2/command/protect.rs`
- Modify: `crates/brain-sync/src/ledger/schema.rs` (step 10: `leases`; the ledger was at step 9 after M5.7), `crates/brain-sync/src/materialize/{exchange,document}.rs`, `src/open_target.rs` (`edit_shell_command`), `src/cli/sync.rs`, `src/tui/action/`, `src/tui/palette/command/{mod,catalog,naming}.rs`, `src/tui/palette/context.rs`, `src/tui/app_actions/entry_commands.rs`
- Docs: `docs/features.md`, `docs/keybindings.md`, `docs/integrations.md` (the file-open path), `docs/data-model.md`

**Port from:** `git show e687c22d:src/command/sync/protection.rs`, `protection_prompt.rs` and `src/tui/protection/` for the command and overlay shape. The owner model is new and smaller.

**Rules.**

*Engine.*
```rust
pub enum LeaseOwner { Manual, Process { pid: u32, started: String } }
pub trait ProcessProbe: Send { fn started(&self, pid: u32) -> Option<String>; }   // None when the process is gone
pub fn protect(state_dir: &Path, path: &RelPath, owner: &LeaseOwner) -> Result<()>;
pub fn unprotect(state_dir: &Path, path: &RelPath) -> Result<usize>;   // removes manual leases, returns how many
pub fn leases(state_dir: &Path) -> Result<Vec<(RelPath, LeaseOwner)>>;
```
- A path with a live lease is not installed over: the install records `protected` in `pending` and moves on. This applies to files and to documents.
- A process lease is live while the probe returns the recorded start string for its process ID. The runner checks a lease when an install needs the path, and all leases every 5 s.
- When a lease ends, by `unprotect` or because its process is gone: remove the row, hint the path so a saved edit is captured, and mark its targets dirty.
- A lease never delays capture or publish.
- The real probe runs `ps -o lstart= -p <pid>`.

*Brain.*
- `brain sync protect <path> [--owner-pid <pid>]` and `brain sync unprotect <path>`. Without a path on a terminal they prompt for one. `--owner-pid` records a process lease with that process's start string, otherwise the lease is manual.
- For a v2 workspace, `open_target::edit_shell_command` returns:

```text
cd '<dir>' && '<brain>' -w '<workspace>' sync protect --owner-pid $$ '<file>' 2>/dev/null; exec ${VISUAL:-${EDITOR:-nvim}} '<file>'
```

  The tab's shell registers itself, then `exec` turns it into the editor with the same process ID. The lease ends when the editor exits. For a legacy workspace the string is unchanged.
- Files opened with the system opener get no lease.
- Palette commands "Protect file from sync" and "Stop protecting file". Each acts on a brain-directory entry and opens the entry picker when none is selected.
- `brain sync status` lists protected paths and their owners.

**Tests:**

| Test | Asserts |
| --- | --- |
| `crates/brain-sync/tests/exchange.rs::a_protected_path_is_not_replaced` | One `protected` row. The local bytes are unchanged. |
| `...::ending_a_lease_captures_the_save_and_resolves` | An edit saved under the lease and an incoming change: after `unprotect` the newer is current and the other is a candidate |
| `...::a_process_lease_ends_when_the_process_is_gone` | With a fake probe |
| `...::a_recycled_process_id_does_not_keep_a_lease_alive` | The probe returns a different start string |
| `...::a_lease_does_not_delay_capture_or_publish` | |
| `crates/brain-sync/tests/tables.rs::a_protected_table_is_not_rewritten` | |
| `open_target::tests::the_edit_command_registers_a_lease_for_v2` | The exact string above, with quoting of a path that holds a single quote |
| `open_target::tests::the_edit_command_is_unchanged_for_legacy` | |
| `sync_engine::commands::protect_and_unprotect_round_trip` | Through the binary, shown in `brain sync status` |
| Palette guard tests | Pass with the two new rows |

- As built: the engine tests live in a new `crates/brain-sync/tests/leases.rs`, not in `exchange.rs` (473 lines) and `tables.rs` (390), which were past or at the file budget; it adds `the_runner_ends_a_lease_whose_process_is_gone`, the owner text round trip, `unprotect` removing only manual leases, and status listing leases (also before an engine bound the ledger, since `brain sync protect` may run first). The install hook was the stub `materialize/install.rs::protected` that both `materialize/mod.rs` and `document/mod.rs` already called, so `exchange.rs` is unchanged. Contract additions (5.8, 5.10): `lease::{LeaseOwner::to_text, parse, SystemProbe}`, `Engine::set_probe`, `Engine::check_leases`, `Status::leases`, `Ledger::redirty_path`. A live process answer is trusted for 5 s by installs so a blocked plan does not spawn `ps` on every pump; the runner's check always asks. The runner checks every 5 s (wall clock, not `RunOptions`) and before each pass starts, so `brain sync unprotect`, which then submits a `Publish` naming the path, applies the held change in that pass. `Engine::recover` moved to `engine/sweep.rs` to keep `engine/mod.rs` under the budget. Brain: `src/sync/v2/lease.rs` (path argument to a workspace-relative path, also through a link to the root; `protect`, `unprotect`, `describe`), `command/protect.rs` (a missing path is prompted on a terminal, otherwise the error names `brain sync protect -w <ws> <path>`); a legacy workspace refuses both. `open_target::edit_shell_command(dir, file, Option<&EditProtection>)` and `open_in_editor_tab(file, Option<&EditProtection>)`; `App::edit_protection` supplies it on a bound workspace. The palette rows are `EntryCommand::{ProtectFromSync, StopProtecting}` (requirement: a file), so the existing entry picker serves them; they have no shortcut, so the shortcut table gained no row. The TUI reaches the engine through two new `SyncEngine` methods, `protect` and `unprotect`. Status lists each leased path with its owners and whether a change waits, and a `protected` row whose lease is gone as "protection ended". The binary tests are `tests/sync_engine/protect.rs` (`protect_and_unprotect_round_trip`, the terminal-less error, and `--owner-pid` with a real process through `ps`). Note: `the_runner_ends_a_lease_whose_process_is_gone` also passes through the poll-driven recheck of blocked plans after 5 s, so it cannot tell the runner's own timer from that path.

**Commit:** `feat(sync): protect files open in an editor from replacement`

---

### M5.9: Setup and workspace migrate under v2

**Kind:** ordinary. **Unit review:** no. **Design:** 4.10 (setup), 4.12 (setup and migrate rows), Appendix B, clarification C10.

**Files:**
- Create: `src/sync/v2/command/setup.rs`
- Modify: `src/sync/setup/sync_block.rs`, `src/sync/setup/mod.rs` (`run_setup_stages`), `src/migration/mod.rs` (`with_activation_lock`), `src/migration/coordinator.rs`, `tests/sync_engine/commands.rs`
- Docs: `docs/features.md` (setup, "Migrating a machine to sync"), `docs/config.md`, `docs/decisions.md` ("Why sync setup/repair are explicit separate states" gains a v2 note)

**Rules:**
- `sync_block()` merges into the existing block: it sets the nine keys it owns and keeps every other key. This also stops setup from discarding `watch`, `max_delete_percent`, `exclude`, `max_size` and `debounce_ms`.
- A setup run by this binary binds the workspace: `protocol = 2`, and `v2_path = "brain-sync-v2"` when absent.
- The identity stages stay: local manifest, remote manifest, claims, adoption.
- In place of the legacy baseline sync: stop a live runner with `v2::client::stop`, then submit `Sync` and follow it. The engine creates `format.json` in an empty store or joins an existing one. A store for another workspace UUID is refused with a message that names both.
- Setup never fails with "another sync owns this workspace" for v2.
- `with_activation_lock`, for a v2 workspace, stops the runner and runs the activation with no sync lock. Where the coordinator ran `run_legacy_migration_sync`, a v2 workspace submits `Sync` and waits for it.

**Tests:**

| Test | Asserts |
| --- | --- |
| `setup::tests::the_sync_block_keeps_unknown_and_tuning_keys` | |
| `sync_engine::commands::setup_on_an_empty_remote_creates_the_store` | `format.json` exists and the registry record has `protocol` 2 |
| `sync_engine::commands::setup_on_a_second_mac_joins_with_no_conflicts_and_no_downloads` | Both Macs start with the same files |
| `sync_engine::commands::setup_stops_a_live_runner_first` | |
| `sync_engine::commands::setup_refuses_a_store_for_another_workspace` | |

- As built: every setup run by this binary binds the workspace, whatever its `protocol` was, and both dispatch arms (legacy and v2) call `sync::setup::run`. Setup gained `--b2-bucket`, `--b2-key-id` and `--b2-app-key` (`cli::SetupCredentials`): a flag skips its prompt, all three skip the walkthrough, and without a terminal a missing value comes from the existing block or the error names the flags (`setup/values.rs`); without a terminal a manifestless nonempty remote is refused with the `--adopt-workspace-id` hint instead of prompting. `sync_block` takes the existing block as anything serializable (the raw JSON in production; `SyncConfig` gained `Serialize`), and `bind_v2` also adds `/<v2_path>/**` to `exclude` once (C21). The runner reads the block from the registry, so the v2 baseline (`v2::command::setup::establish`) stops the runner, writes the block, then follows one `Sync`; when that fails it writes the previous block back and stops the runner it started, which keeps the legacy rule that a failed setup saves nothing. Milestone review fix: the block put back keeps `/<v2_path>/**` in `exclude` (C21; `rollback_block`), and with no previous block the key is removed (`env::remove_raw`) instead of written as `{}`. `run_setup_stages` keeps the legacy UUID lock and is used while the workspace is still on the legacy protocol, so no bisync runs while it is rebound; a v2 workspace goes through the new `run_unlocked_setup_stages`. The legacy empty-remote task-schema preflight is dropped from setup (the tables sync through the adapters; `csv_sync::classify_remote_csvs_for_setup` was deleted). The identity stages are unchanged, so on a remote without a manifest the first run only stages the ownership claim and the second elects it; the tests run setup twice in that case. The engine's own store check already refused a mismatched `format.json` naming both UUIDs. `with_activation_lock` is unchanged: the coordinator now calls `migration::activate_for`, which takes it for a legacy workspace and otherwise stops the runner (`activate_with`, tested with the legacy lock held), and `final_sync` picks `run_legacy_migration_sync` or `v2::command::setup::sync_and_wait`. The binary tests live in `tests/sync_engine/setup.rs`, since `commands.rs` is near the file budget; the join test checks the summary (`applied 0 files`, `0 conflicts`), the conflict list and that no local file's inode changed.

**Commit:** `feat(sync): create or join the new store from setup`

---

### M5.10: System tests through the binary

**Kind:** ordinary. **Unit review:** no. **Design:** 6 (system tests row), 4.12 (enforcement), 1 (R1 to R4).

**Files:**
- Create: `tests/sync_engine/{r_cases,never_blocks,crash}.rs`
- Modify: `tests/sync_engine.rs`, `tests/sync_engine/support.rs`, `docs/testing.md`

**Rules:**
- Tests only. A failure is a defect in an earlier unit and is fixed there.
- Every scenario uses two `Mac` values on one `World`, and only the binary, the file system and `brain_sync::client::status` for waiting.
- A flow that needs the TUI is driven in a PTY with a stub agent command, using the harness the existing acceptance tests use (`tests/agent_characterization.rs` and its neighbors): the stub writes a marker file when it starts. If a flow cannot be reached through that harness, drive it at the highest level the harness reaches and say so in the test's name and doc comment.

**R cases** (`r_cases.rs`), each ending with both Macs' trees equal:

| Test | Scenario |
| --- | --- |
| `r1_a_later_note_edit_survives_its_own_earlier_upload` | Write, `brain sync`, write again, `brain sync --pull`: the second version stays. Sync both: both hold it, no conflict. |
| `r2_a_repeated_same_day_task_edit_survives` | Two `brain tasks set` on one field with a sync between, then a pull |
| `r3_two_macs_editing_different_task_fields_keep_both` | |
| `r4_concurrent_edits_keep_both_versions` | Both Macs edit one note offline. After syncing, the newer is current on both, `conflicts --json` lists the older, and `restore` brings it back on both. |
| `control_a_note_edited_once_survives_a_pull` | |
| `control_sequential_macs_merge_different_fields` | |
| `control_same_day_edits_with_full_syncs_between_survive` | |

**Nothing waits** (`never_blocks.rs`). Each test first starts a 4 MB upload with `RCLONE_BWLIMIT=4k` and waits until `status` shows the transfer. Each asserted action must finish while the transfer is still in flight:

| Test | Action |
| --- | --- |
| `a_task_command_completes_during_a_transfer` | `brain tasks add` |
| `the_tui_opens_and_starts_its_agent_during_a_transfer` | The stub agent's marker appears |
| `daily_triage_starts_during_a_transfer` | The skill session's stub marker appears. It is not queued. |
| `quitting_and_reopening_starts_the_agent_at_once` | Quit the TUI while the transfer runs, reopen: the marker appears again |
| `a_receiver_run_starts_within_three_seconds_during_a_transfer` | |
| `share_is_not_refused_during_a_transfer` | Up to the stage that needs the real network |
| `sync_setup_stops_the_runner_and_proceeds_during_a_transfer` | |
| `a_small_edit_on_the_other_mac_arrives_during_a_transfer` | Mac B's note reaches Mac A while A's large upload continues |

**Crash** (`crash.rs`):

| Test | Scenario |
| --- | --- |
| `killing_the_runner_mid_install_needs_no_manual_sync` | Mac B is installing 200 files with throttled downloads. Kill the process named in the lock file. An agent session then starts. A later task command starts a runner, and B converges with no `brain sync`. |
| `killing_the_runner_mid_upload_publishes_exactly_once` | |

**Docs:** in `docs/testing.md`, describe `tests/sync_engine.rs`: the world, the alias shim, how a transfer is held, and how to run one file.

**Commit:** `test(sync): prove R1 to R4 and non-blocking flows through the binary`

---

## Milestone gate

- [ ] `cargo test --release --workspace` passes, with rclone installed so no sync test is skipped.
- [ ] `cargo clippy --release --workspace --all-targets -- -D warnings` passes.
- [ ] `cargo test --release --test sync_engine --test sync_never_blocks` passes.
- [ ] Every row of the table in design 4.12 has a passing test named in M5.6, M5.7 or M5.10. List them in the progress entry.
- [ ] Legacy sync tests (`sync_local`, `sync_cli`, `sync_trigger_workspace`, `sync_repro`) still pass unchanged.
- [ ] Contracts in the master plan match the code.
- [ ] Milestone review, one fix round.
- [ ] Progress file entry completed.
