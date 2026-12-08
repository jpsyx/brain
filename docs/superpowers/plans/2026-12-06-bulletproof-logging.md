# Bulletproof Logging Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Move Brain's run logs to `~/.cache/brain/logs/` with role/workspace/start-time naming, 10 MiB rotation, multi-file session tracking, 10-day non-blocking retention, SSH/tmux OSC 52 + local clipboard support, TUI log-path and log-search modals, CLI parity (`brain logs path|list|search`), and comprehensive privacy-safe diagnostic logging across receiver, server, TUI, agents, skill sessions, sync (v2 & v1), migrations, and installer.

**Architecture:** Split `src/logging.rs` into focused submodules under `src/logging/` (`mod`, `naming`, `writer`, `index`, `retention`, `error_fmt`, `export`, `receiver_lifecycle`) and add `src/clipboard.rs` first as the foundation (Task 1). Then execute five completely file-disjoint feature and instrumentation tasks (Tasks 2 through 6) against that foundation, followed by integration, documentation contract updates, and version bump to `0.113.0` (Task 7).

**Tech Stack:** Rust 2024 (edition), `clap`, `ratatui`, `crossterm`, `chrono`, `base64`, `serde`/`serde_json`, `rusqlite`, `fs2`, `nix`, `anyhow`, Python 3 / JS / TS hooks, POSIX shell (`install.sh`, `run.sh`).

**Spec:** [2026-12-06-bulletproof-logging-design.md](../specs/2026-12-06-bulletproof-logging-design.md)

**Order:** Task 1 (foundation, in main worktree) -> Tasks 2, 3, 4, 5, 6 (disjoint child worktrees in parallel waves) -> Task 7 (merge, docs, version `0.113.0`, full verification).

---

## 1. Rules for Every Task

| Rule | Requirement |
| --- | --- |
| Red/Green TDD | Write the failing test first, run it and watch it fail, implement minimal code to pass, then refactor. |
| Privacy & redaction | Never log secrets, API keys, webhook secrets, phone numbers, email addresses, message bodies, prompts, answers, transcripts, or raw `BRAIN_RECEIVER_JOB_TOKEN`. Preserve `ReceiverLifecycleEvent` exact format and post-commit-only emission. Never add forbidden words to `src/tui/app_brain/receiver/diagnostic.rs`. Never derive/delegate `Debug` on protected receiver/agent/reply types. |
| Architecture guards | Keep zero new fields on `App`, `AppContext`, `ShellState`, `BrainPanelState`, `AppServices`, `StatusState`, `TasksState`. Keep `handle_logs_key(shell: &mut ShellState, code: KeyCode, ctrl: bool) -> bool` exact signature. No wildcard imports in production `src/tui/**`. No concrete frontend names or snapshot field names in `src/tui/receiver/**`, `src/tui/app_brain/receiver/**`, or `src/tui/state/services.rs`. |
| Module size | No `part_<digits>.rs` filenames. Keep every file under `src/state/receiver/**`, `src/server/delivery/**`, `src/tui/state/services/receiver_*.rs`, and `src/tui/app_brain/receiver/**` at or below 400 non-blank production lines (`tests/module_structure.rs`). |
| Build & lint | No `unsafe`. `cargo clippy --release --all-targets -- -D warnings` clean. Never run two Cargo builds concurrently in the same worktree. |
| Hygiene | No em dashes in docs/prose. No personal paths, hosts, or tooling names anywhere. |

---

## 2. File Ownership Map (Zero Overlap Across Tasks 2-6)

| File / Tree | Task | Responsibility |
| --- | --- | --- |
| `src/logging/{mod,naming,writer,index,retention,error_fmt}.rs` | Task 1 | Core logger, naming/parsing, rotation, session history, sidecars, retention, error-chain formatting |
| `src/clipboard.rs`, `src/open_target.rs`, `src/lib.rs` | Task 1 | Smart local + OSC 52 + tmux passthrough clipboard |
| `src/main.rs`, `src/skills/repair.rs` | Task 1 | Early logging init, `bind_workspace`, panic hook, fatal error logging, migration logging |
| `tests/{verbose_cli,receiver_setup_security,sync_engine/tui,status_read_only_sections/run_log_*}.rs`, `tests/logging_core.rs`, `tests/clipboard.rs` | Task 1 | Updated log-location contracts + new core logging & clipboard tests |
| `src/tui/{action/global,palette/command/{catalog,naming},overlay/mod,event_loop/{modal_route,run},draw/mod,draw_modals/{mod,log_path,log_search},handlers/{mod,log_path,log_search},app_actions/{global,logs,commands},logs_view,modal_state}.rs` | Task 2 | `CopyCurrentLogPath` & `SearchBrainLogs` palette commands, modals, Logs view auto-load/title, slow-tick warning |
| `src/tui/tests/**`, `src/tui/app_brain/tests/manual_session/palette.rs` | Task 2 | Palette, modal width/wrap, multi-file selection, search filtering, Logs view tests |
| `src/cli/logs.rs`, `src/command/logs/{mod,path,list,interactive}.rs`, `src/command/dispatch.rs` (`Cmd::Logs` arm) | Task 3 | `brain logs path`, `brain logs list`, `brain logs search`, `brain logs [FILE] [--copy]`, interactive TTY picker |
| `tests/log_export.rs`, `tests/log_export_process.rs`, `tests/log_cli.rs` | Task 3 | CLI parity tests (path, list, search, json, copy, TTY/non-TTY, help purity) |
| `src/server/**`, `src/state/**`, `src/tui/receiver/**`, `src/tui/app_brain/receiver/**`, `src/tui/state/services/receiver_*.rs`, `src/command/server/**` | Task 4 | Full receiver/server/state/delivery/control diagnostic instrumentation, `server/active-log.json`, `active.rs` tick-flood fix, 6h retention in server |
| `scripts/{agent_session_start_hook,agent_session_stop_hook,receiver_observation_bridge}.py`, `scripts/opencode_brain_plugin.js`, `scripts/pi_brain_extension.ts` | Task 4 | Content-free daily hook log in `~/.cache/brain/logs/`, stop-hook stderr/exit capture, `pi_brain_extension.ts` dead-code fix |
| `tests/receiver_diagnostics.rs` (+ targeted receiver/server/hook tests) | Task 4 | Regression tests proving all 3 recurring bugs are diagnosable from logs while privacy/boundary/module guards stay green |
| `src/tui/runtime/{mod,builder,terminal,tick,legacy}.rs`, `src/tui/singleton.rs`, `src/tui/event_loop/setup/mod.rs`, `src/tui/state/status.rs`, `src/tui/{search_view,tree_view}.rs`, `src/tui/share/**`, `src/tui/task_mutation/**`, `src/tui/app_actions/{entry_commands,receiver,triage}.rs`, `src/tui/app_brain/{launch,lifecycle}.rs`, `src/tui/app_manual_session/**`, `src/tui/app_skill_session/**`, `src/skill_session/**`, `src/agent/**`, `src/pty_pane.rs` | Task 5 | TUI `active-logs.json` & 6h retention trigger, startup/shutdown stage timings, `StatusState::set_error` logging, `AgentController` + all 4 frontends + `PtyPane` + skill/manual sessions logging |
| `crates/brain-sync/**`, `src/sync/**`, `src/tui/app_sync.rs`, `src/tui/sync_engine/**`, `src/startup_migration/**`, `src/migration/**`, `src/workspace/**`, `src/skills/**` (except `repair.rs`), `src/command/sync.rs`, `install.sh`, `run.sh` | Task 6 | `brain-sync` `LogSink`, `sync-v2/active-log.json`, `rcd.log` rotation, v2 & legacy v1 sync logging, startup/workspace migration + bootstrap + skills + installer logging |
| `Cargo.toml`, `Cargo.lock`, `README.md`, `docs/{architecture,features,keybindings,integrations,data-model,config,decisions,testing}.md`, `tests/workspace_docs.rs` | Task 7 | Merge branches, bump to `0.113.0`, update all docs per contract, run full release gates |

---

## 3. Shared API Contracts (Defined in Task 1, Consumed by Tasks 2-6)

All signatures below are exact so parallel workers in Tasks 2-6 compile cleanly against Task 1:

### `crate::logging` (`src/logging/mod.rs`)
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProcessRole {
    Tui,
    Server,
    Runner,
    Cli,
    Migration,
    Hook,
    Install,
    Unknown,
}

impl ProcessRole {
    pub const fn as_str(self) -> &'static str;
    pub fn parse(value: &str) -> Self;
    pub const fn display_label(self) -> &'static str;
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SessionLogFile {
    pub path: PathBuf,
    pub role: ProcessRole,
    pub workspace: String,
    pub started_at: chrono::DateTime<chrono::Local>,
    pub ended_at: Option<chrono::DateTime<chrono::Local>>,
    pub is_current: bool,
}

#[derive(Debug, Clone)]
pub struct LogInitConfig {
    pub role: ProcessRole,
    pub workspace: Option<String>,
    pub verbose: bool,
    pub stdout: bool,
    pub logs_dir: Option<PathBuf>,
    pub max_file_bytes: Option<u64>,
}

pub fn init(verbose: bool, stdout: bool) -> io::Result<Guard>;
pub fn init_with(config: LogInitConfig) -> io::Result<Guard>;
pub fn bind_workspace(canonical_workspace: &str, workspace_id: Option<&str>);
pub fn set_on_session_change(callback: Option<Arc<dyn Fn(&[SessionLogFile]) + Send + Sync>>);
pub fn log(message: impl AsRef<str>);
pub fn log_error(context: &str, error: &anyhow::Error);
pub fn format_error_chain(error: &(dyn std::error::Error + 'static)) -> String;
pub fn path() -> Option<PathBuf>;
pub fn session_files() -> Vec<SessionLogFile>;
pub fn register_related_file(file: SessionLogFile);
pub fn mark_related_file_ended(path: &Path, ended_at: chrono::DateTime<chrono::Local>);
pub fn default_logs_dir() -> PathBuf;
pub fn logs_dir_from_home(home: &Path) -> PathBuf;
pub fn daily_hook_log_path(logs_dir: &Path, workspace: &str, date: chrono::NaiveDate) -> PathBuf;
pub fn set_stdout_enabled(enabled: bool);
pub fn redact_argv(argv: &[String]) -> Vec<String>;
```

### `crate::logging::index` (`src/logging/index.rs`)
```rust
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LogFileEntry {
    pub path: PathBuf,
    pub date: chrono::NaiveDate,
    pub started_at: chrono::DateTime<chrono::Local>,
    pub ended_at: Option<chrono::DateTime<chrono::Local>>,
    pub active: bool,
    pub role: ProcessRole,
    pub workspace: String,
    pub pid: Option<u32>,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ActiveSessionPointer {
    pub pid: u32,
    pub generation: Option<String>,
    pub started_at: chrono::DateTime<chrono::Local>,
    pub current_path: PathBuf,
    pub files: Vec<SessionLogFile>,
}

pub fn discover_logs(logs_dir: &Path, active_paths: &HashSet<PathBuf>) -> io::Result<Vec<LogFileEntry>>;
pub fn matches_query(entry: &LogFileEntry, words: &[String], today: chrono::NaiveDate) -> bool;
pub fn write_active_pointer(path: &Path, pointer: &ActiveSessionPointer) -> io::Result<()>;
pub fn read_live_active_pointer(path: &Path) -> Option<ActiveSessionPointer>;
pub fn remove_active_pointer(path: &Path);
pub fn workspace_active_logs_path(workspace_paths: &crate::workspace::WorkspacePaths) -> PathBuf;
pub fn server_active_log_path(server_paths: &crate::server::ServerPaths) -> PathBuf;
pub fn runner_active_log_path(workspace_paths: &crate::workspace::WorkspacePaths) -> PathBuf;
```

### `crate::logging::retention` (`src/logging/retention.rs`)
```rust
pub const RETENTION_DAYS: i64 = 10;
pub const MAX_TOTAL_BYTES: u64 = 500 * 1024 * 1024;
pub const CLEANUP_INTERVAL_SECS: u64 = 6 * 60 * 60;
pub const CLI_CLEANUP_INTERVAL_SECS: u64 = 24 * 60 * 60;
pub const SERVER_LOG_ROTATE_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CleanupSummary {
    pub deleted_files: usize,
    pub freed_bytes: u64,
    pub errors: usize,
}

pub fn spawn_background_cleanup_if_due(logs_dir: PathBuf, server_log: Option<PathBuf>, protected: HashSet<PathBuf>);
pub fn run_cleanup_if_due(logs_dir: &Path, interval_secs: u64, max_deletes: Option<usize>, protected: &HashSet<PathBuf>) -> Option<CleanupSummary>;
pub fn run_cleanup(logs_dir: &Path, now: SystemTime, max_age_secs: u64, max_total_bytes: u64, max_deletes: Option<usize>, protected: &HashSet<PathBuf>) -> CleanupSummary;
pub fn rotate_server_log_if_large(server_log: &Path, logs_dir: &Path, max_bytes: u64) -> io::Result<Option<PathBuf>>;
```

### `crate::clipboard` (`src/clipboard.rs`)
```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardBackend {
    Pbcopy,
    WlCopy,
    Xclip,
    Xsel,
    Osc52Direct,
    Osc52TmuxPassthrough,
    Osc52TmuxClipboard,
    Osc52TmuxPassthroughUnverified,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardReport {
    pub backend: ClipboardBackend,
    pub detail: String,
}

pub fn copy_path(path: &Path) -> anyhow::Result<ClipboardReport>;
pub fn copy_text(text: &str) -> anyhow::Result<ClipboardReport>;
pub fn encode_osc52_direct(bytes: &[u8]) -> Vec<u8>;
pub fn encode_osc52_tmux_passthrough(bytes: &[u8]) -> Vec<u8>;
```

---

## 4. Bite-Sized Tasks

### Task 1: Core Logging Engine, Early Init, Sidecar Tracking, Retention & Smart Clipboard

**Files:**
- Delete: `src/logging.rs` (migrated to `src/logging/mod.rs`)
- Create: `src/logging/{mod,naming,writer,index,retention,error_fmt}.rs`
- Create: `src/clipboard.rs`
- Modify: `src/lib.rs`, `src/open_target.rs`, `src/main.rs`, `src/skills/repair.rs`
- Modify: `tests/verbose_cli.rs`, `tests/receiver_setup_security.rs`, `tests/status_read_only_sections/run_log_snapshot.rs`, `tests/status_read_only_sections/run_log_liveness.rs`, `tests/sync_engine/tui.rs`
- Create: `tests/logging_core.rs`, `tests/clipboard.rs`

- [ ] **Step 1 (RED): Write failing tests for naming, rotation, workspace binding, retention, sidecars, and clipboard.**
  Create `tests/logging_core.rs` covering:
  - Filename format & pure parser round-trip (`2026-12-06T18-30-45__tui__brain__p1234.log`, rotated `__r002`, daily hook `__daily`, sanitized workspace slug, unrecognized fallback).
  - Size rotation at injected small limit (e.g., 256 bytes): creates `__r002`, stamps `ended_at` on segment 1, writes rotation footer + continued header, preserves both in `session_files()`.
  - Atomic `bind_workspace`: renames `global` -> `family`, updates `path()` and `session_files()`, continues writing to the renamed file.
  - Retention cleanup: deletes `.log` files older than 10 days, enforces `max_total_bytes` cap deleting oldest first, skips symlinks, skips protected active paths and files < 5 minutes old, respects 6-hour `.last-cleanup` throttle, and rotates oversized `server.log` into `logs_dir`.
  - `ActiveSessionPointer` write/read with live PID (current PID) vs dead PID (returns `None`).
  - `format_error_chain` flattens multi-cause `anyhow::Error` into one line.
  - Binary test: fatal error logged via `exit_with_error` appears in `~/.cache/brain/logs/*.log`; read-only status probe creates no file in `~/.cache/brain/logs/`.
  Create `tests/clipboard.rs` covering:
  - Pure `select_clipboard_backend` matrix: local macOS -> `Pbcopy`; `SSH_CONNECTION` -> `Osc52Direct`; `SSH_TTY` -> `Osc52Direct`; `TMUX` with `allow-passthrough=on|all` -> `Osc52TmuxPassthrough`; `TMUX` with `set-clipboard=on|external` -> `Osc52TmuxClipboard`; `TMUX` with both `off` -> `Err`; `TMUX` probe unavailable -> `Osc52TmuxPassthroughUnverified`; `TERM=dumb` over SSH/tmux -> `Err`.
  - Exact byte output of `encode_osc52_direct` (`\x1b]52;c;<b64>\x07`) and `encode_osc52_tmux_passthrough` (`\x1bPtmux;\x1b\x1b]52;c;<b64>\x07\x1b\\`).
  - OSC 52 payload > 74,000 bytes returns clear error.
  Run `cargo test --release --test logging_core --test clipboard` and verify FAIL.

- [ ] **Step 2 (GREEN): Implement `src/logging/{mod,naming,writer,index,retention,error_fmt}.rs`.**
  - Move existing `ReceiverLifecycleEvent` re-exports, `TEST_CAPTURE`, `RECEIVER_LIFECYCLE_CAPTURE`, `redact_argv`, and `export` cleanly into `src/logging/`.
  - Implement `Logger` with `0o700` dir, `0o600` `create_new` open with collision retries, 10 MiB default rotation (`max_file_bytes`), `bind_workspace` rename, `SessionLogFile` tracking + `register_related_file` / `mark_related_file_ended`, `on_session_change` callback, poison recovery, and write-error recovery with dropped-line counter.
  - Implement chained panic hook in `init_with`.
  - Implement `index.rs` (`discover_logs`, `matches_query` supporting `today`/`yesterday`, sidecar read/write with `pid_is_alive` via `kill(pid, 0)` / `nix::sys::signal::kill`).
  - Implement `retention.rs` (10 days, 500 MiB, 6-hour `.last-cleanup` stamp, regular files only with `symlink_metadata`, active/recent protection, `rotate_server_log_if_large` using `fs2::FileExt::lock_exclusive`).

- [ ] **Step 3 (GREEN): Implement `src/clipboard.rs` and wire `src/open_target.rs` & `src/lib.rs`.**
  - Implement pure `ClipboardEnv` + `TmuxClipboardCaps` selector, OSC 52 direct & tmux DCS passthrough encoders (using `base64::engine::general_purpose::STANDARD`), bounded tmux option probe (`tmux show-options -gv allow-passthrough` / `set-clipboard`), `/dev/tty` writer, macOS `pbcopy`, Linux `wl-copy`/`xclip`/`xsel`.
  - Update `src/open_target.rs::copy_to_clipboard` and `copy_text_to_clipboard` to delegate to `crate::clipboard` (mapping `Ok(_)` -> `Ok(())`), preserving exact `pbcopy` failure message when local macOS `pbcopy` exits non-zero.

- [ ] **Step 4 (GREEN): Wire early init, `bind_workspace`, and fatal error logging in `src/main.rs` and `src/skills/repair.rs`.**
  - Classify `ProcessRole` from `Cli` (`Tui`, `Server`, `Runner`, `Migration`, `Cli`).
  - Skip file creation for `is_read_only_status(&cli)` and `Cmd::Logs(_)`, while setting `logging::set_stdout_enabled(true)` for `Cmd::Logs` when `cli.verbose` and `!removal_json` and not a data-stdout subcommand (`path`/`list`/`search`).
  - Initialize logging BEFORE `recover_interrupted_pull` and `startup_migration::run_current()`.
  - Initialize best-effort `ProcessRole::Migration` logging inside `InternalMigration` and `RefreshWorkspaceSkills`.
  - Move `logging::init_with` ahead of `run_current_with_refresh` in `src/skills/repair.rs`.
  - Call `logging::bind_workspace(ctx.workspace.name().as_str(), Some(&ctx.workspace.id().to_string()))` right after `workspace::bootstrap` succeeds.
  - Call `logging::log_error("fatal exit", error)` inside `exit_with_error` before dropping `log_guard`.
  - Trigger non-blocking `retention::run_cleanup_if_due(..., CLI_CLEANUP_INTERVAL_SECS, Some(50), ...)` on non-read-only CLI exit (fast, capped at 50 files).

- [ ] **Step 5: Update existing log-location tests to observe `~/.cache/brain/logs/`.**
  - `tests/verbose_cli.rs`: assert `log_path` lives under `home/.cache/brain/logs/`, contains `__cli__`, ends with `.log`.
  - `tests/receiver_setup_security.rs`: scan `home/.cache/brain/logs/` for `*__p{pid}*.log`.
  - `tests/status_read_only_sections/run_log_snapshot.rs` & `run_log_liveness.rs`: scan `home/.cache/brain/logs/` (and `/tmp` too if needed) matching new `__p<pid>` log filename pattern so status-probe purity is genuinely enforced!
  - `tests/sync_engine/tui.rs`: `Tui::log()` scans `home.join(".cache/brain/logs")` for `*__p{pid}*.log`.

- [ ] **Step 6: Verify & commit.**
  Run:
  ```sh
  cargo test --release --test logging_core --test clipboard --test verbose_cli --test receiver_setup_security --test status_read_only --test log_export --test log_export_process
  cargo test --release logging::
  cargo clippy --release --all-targets -- -D warnings
  ```
  Commit: `feat(logging): move run logs to ~/.cache/brain/logs with rotation, retention, and OSC 52 clipboard`

---

### Task 2: TUI Palette Actions, Copy-Log-Path Modal, Log-Search Modal & Logs View Fix

**Files:**
- Modify: `src/tui/action/global.rs`, `src/tui/palette/command/{catalog,naming}.rs`, `src/tui/overlay/mod.rs`, `src/tui/modal_state.rs`, `src/tui/event_loop/{modal_route,run}.rs`, `src/tui/draw/mod.rs`, `src/tui/draw_modals/mod.rs`, `src/tui/handlers/mod.rs`, `src/tui/app_actions/{global,logs,commands}.rs`, `src/tui/logs_view.rs`
- Create: `src/tui/draw_modals/{log_path,log_search}.rs`, `src/tui/handlers/{log_path,log_search}.rs`
- Modify: `src/tui/tests/palette_sections/parent_set.rs` (if count/labels checked), `src/tui/app_brain/tests/manual_session/palette.rs`
- Create: `src/tui/tests/log_modals.rs` (or module wired into `src/tui/tests/`)

- [ ] **Step 1 (RED): Write failing tests for palette rows, modal width/wrapping, multi-file session picking, log search filtering, and Logs view auto-load.**
  - Palette tests: `"Copy current log path"` and `"Search brain logs"` appear in all three main views (`Tasks`, `BrainSearch`, `Logs`) with `shortcut_for == None`; parent-set invariant holds.
  - `log_path_modal_width(term_width, longest_path)`: for a 105-char path in a 140-col terminal, returns `>= 105 + chrome` (fits on ONE line with NO wrapping); in a 60-col terminal, clamps to `<= 60` and enables wrapping.
  - `LogPathModalState`: single-file renders path + honest clipboard status (`Copied via ...` or `Could not copy: ...`); multi-file lists every segment/child with start/end time, `[current]` badge, `j`/`k`/`1..9` selection, `Enter`/`c` copies selected path, `v` opens in Logs view, `Esc`/`q` closes.
  - `LogSearchState`: filters across date (`2026-12-06`, `today`, `yesterday`), time range, role (`server`, `tui`, `runner`, `hook`), workspace, filename; typing letters like `c`, `o`, `v` updates filter instead of closing/copying; `Enter` opens selected file in `LogsView`; `Ctrl+O` opens in editor; `Ctrl+Y` copies path with honest inline feedback; `Esc` closes.
  - Cycling to `MainView::Logs` via `Ctrl+L`/`Ctrl+H` when `logs_view` is `None` auto-populates it from `context.log_path()` (non-blank!).
  - `LogsView::load(LogKind::Receiver, path)` stays bounded (no unbounded `read_to_string`).
  Run targeted `cargo test --release` and confirm FAIL.

- [ ] **Step 2 (GREEN): Add `GlobalAction::{CopyCurrentLogPath, SearchBrainLogs}` and palette catalog/naming.**
  - Register in `src/tui/action/global.rs` (`shortcut` returns `None`), `src/tui/palette/command/catalog.rs` (right after `ShowBrainLogs`), and `src/tui/palette/command/naming.rs` (`"Copy current log path"`, `"Search brain logs"`).
  - Dispatch in `src/tui/app_actions/global.rs`.

- [ ] **Step 3 (GREEN): Implement `Overlay::LogPath` and `Overlay::LogSearch` + modals + handlers.**
  - Add `LogPathModalState`, `LogCopyStatus`, `LogSearchState` in `src/tui/modal_state.rs` (or dedicated submodules re-exported cleanly without wildcard imports).
  - Add `Overlay::{LogPath, LogSearch}` and `ModalInput::{LogPath, LogSearch}` in `src/tui/overlay/mod.rs` (+ overlay unit tests).
  - Implement `App::open_copy_log_path_modal` and `App::open_log_search_modal` in `src/tui/app_actions/logs.rs`:
    - `open_copy_log_path_modal` reads `logging::session_files()`, merges any workspace daily hook log modified since TUI startup, immediately attempts `clipboard::copy_path(&current_path)`, records honest `LogCopyStatus`, and opens `Overlay::LogPath`.
    - `open_log_search_modal` discovers logs via `logging::index::discover_logs` and opens `Overlay::LogSearch`.
  - Implement `src/tui/draw_modals/log_path.rs` (pure `log_path_modal_width`, single-line path display with wrap-only-when-narrow, multi-file list with date/time-range/role/workspace/`[current]`) and `src/tui/draw_modals/log_search.rs` (live query bar, aligned columns, full-path footer, inline status).
  - Implement `src/tui/handlers/log_path.rs` and `src/tui/handlers/log_search.rs`, wire in `src/tui/event_loop/modal_route.rs` and `src/tui/draw/mod.rs`.

- [ ] **Step 4 (GREEN): Fix `LogsView` auto-load, title display, bounded receiver filter, and slow-tick / command error logging.**
  - Update `src/tui/logs_view.rs`: store `source_label: String` shown in border title, add `LogsView::load_file(path, kind)`, bound `LogKind::Receiver` via `recent_logs` (or tail read).
  - Update `src/tui/event_loop/run.rs`: when `Ctrl+L`/`Ctrl+H` lands on `MainView::Logs` and `app.shell.logs_view().is_none()`, call `app.show_logs_view(LogKind::Brain)`; log event loop entry/exit and warn when a single tick+draw exceeds 250ms.
  - Update `src/tui/app_actions/commands.rs`: log `run_open_agenda`, `run_open_habits`, and `open_url` errors with full cause chain.

- [ ] **Step 5: Verify & commit.**
  Run:
  ```sh
  cargo test --release tui::
  cargo test --release --test tui_overlay_architecture --test tui_dependencies_architecture --test tui_construction_boundary --test tui_state_aggregates_architecture
  cargo clippy --release --all-targets -- -D warnings
  ```
  Commit: `feat(tui): add Copy current log path and Search brain logs modals and fix Logs view`

---

### Task 3: CLI Parity (`brain logs path`, `brain logs list`, `brain logs search`, Interactive Picker)

**Files:**
- Modify: `src/cli/logs.rs`, `src/command/dispatch.rs` (`Cmd::Logs` arm only)
- Delete: `src/command/logs.rs` (migrated to `src/command/logs/mod.rs`)
- Create: `src/command/logs/{mod,path,list,interactive}.rs`
- Modify: `tests/log_export.rs`, `tests/log_export_process.rs`
- Create: `tests/log_cli.rs`

- [ ] **Step 1 (RED): Write failing CLI tests in `tests/log_cli.rs` and `tests/log_export.rs`.**
  - `brain logs path` reads live PID-verified `active-logs.json` for selected/default workspace and prints ONLY the exact active path to stdout (even if a newer CLI log exists in `~/.cache/brain/logs/`!).
  - `brain logs path --all` prints every session log file (rotated + child server/runner).
  - `brain logs path --role server` reads live `server/active-log.json`; falls back to latest server log when server is stopped.
  - `brain logs path --copy` copies the resolved path via clipboard (honest error on failure).
  - `brain logs path --json` outputs structured JSON.
  - `brain logs list` and `brain logs search` with query words filter across date, time range, role, workspace, filename; `--role`, `-w`/`--workspace`, `--days`, `--limit`, `--json` work; exit 0 on matches, exit 1 on 0 matches; stdout contains only table/JSON (never progress chatter).
  - `brain logs <FILE>` and `brain logs <FILE> --copy` remain 100% backwards compatible (`tests/log_export_process.rs`).
  - `brain logs --help`, `brain logs path --help`, `brain logs list --help`, `brain logs search --help` all exit 0 with examples and create ZERO files in `HOME`.
  Run `cargo test --release --test log_cli --test log_export --test log_export_process` and verify FAIL.

- [ ] **Step 2 (GREEN): Update `src/cli/logs.rs` and `src/command/dispatch.rs`.**
  - Add `LogsAction::{Path, List (alias ls), Search, Open}` while keeping optional positional `file` + `--copy` (`subcommand_negates_reqs = true`, `args_conflicts_with_subcommands = true`).
  - Include rich help text + worked examples per `cli-command-conventions`.
  - Pass `cli.workspace.as_deref()` into `command::logs::run(&args, cli.workspace.as_deref())` and log `"dispatch logs"`.

- [ ] **Step 3 (GREEN): Implement `src/command/logs/{mod,path,list,interactive}.rs`.**
  - `path.rs`: read-only registry lookup for `-w` / default workspace (gracefully tolerating missing/broken registry); resolve live `active-logs.json` / `server/active-log.json` / `sync-v2/active-log.json` before falling back to newest matching log in `~/.cache/brain/logs/`; clean stdout, themed stderr notes/errors (`❌ ... \n  ⚠️ ...`).
  - `list.rs`: shared pure filter/formatter for `list` and `search`; aligned dark-terminal themed table (`Theme::active()`), plain when piped/`NO_COLOR`, `--json`, exit 1 on 0 matches.
  - `interactive.rs`: ratatui `/dev/tty` interactive listing for unfiltered human-TTY `brain logs`, `brain logs list`, and `brain logs search` (`↑/↓` + `j`/`k`, bold-green cursor, `/` live filter, auto-focused for `search`, `Enter` details view, `c` copy path, `o` open in text editor, `q`/`Esc` quit). Cleanly restores terminal state on exit/Ctrl-C.

- [ ] **Step 4: Verify & commit.**
  Run:
  ```sh
  cargo test --release --test log_cli --test log_export --test log_export_process
  cargo clippy --release --all-targets -- -D warnings
  ```
  Commit: `feat(cli): add brain logs path, list, and search with interactive picker`

---

### Task 4: Receiver, Shared HTTP Server, Durable State, TUI Receiver Runtime & Hooks Instrumentation

**Files:**
- Modify: `src/server/{http_workers,request,security,provider}.rs`, `src/server/http/request.rs`, `src/server/lifecycle/{process,election,state}.rs`, `src/server/control/{server,heartbeat,client,receiver_authority}.rs`, `src/server/control/server/{listener,shared_request}.rs`, `src/server/receiver/{http/mod,http/sms,http/email/mod,http/email/fetch,dispatch/deliveries,dispatch/pipeline,attachments}.rs`, `src/server/reply/receipt.rs`, `src/server/delivery/{provider_attempt,executor}.rs`
- Create: `src/state/receiver/store/diag.rs`
- Modify: `src/state/{database,session_store}.rs`, `src/state/receiver/store/{mod,claim,claim/next,claim/recovery,observation,session,completion/transaction,reconciliation,reconciliation/terminal,reconciliation/cleanup,reconciliation/spawned_cleanup,delivery/claim,delivery/result,delivery/reconciliation,answer_cleanup,control,work_summary}.rs` (keeping every file <= 400 production lines!)
- Create: `src/tui/app_brain/receiver/diag.rs` (no forbidden tokens!)
- Modify: `src/tui/receiver/attachments.rs`, `src/tui/app_brain/receiver/{dispatch,attachment_dispatch,launch,resume,launch_effects,active,active/terminal,artifact,cleanup,recovery,recovery_launch,recovery_launch/claim,recovery_launch/pre_spawn_cleanup,recovery_launch/effects/activation,recovery_launch/effects/cleanup,answer_cleanup,shutdown,control}.rs`, `src/tui/state/services/{receiver_delivery,receiver_start_notice}.rs`, `src/tui/state/brain/sessions/receiver.rs`
- Modify: `src/command/server/{lifecycle,killall,habits}.rs`, `src/command/server/receiver/{mod,enablement,details,hooks,setup/transaction}.rs`
- Modify: `scripts/{agent_session_start_hook,agent_session_stop_hook,receiver_observation_bridge}.py`, `scripts/opencode_brain_plugin.js`, `scripts/pi_brain_extension.ts`
- Create: `tests/receiver_diagnostics.rs`

- [ ] **Step 1 (RED): Write failing diagnostic regression tests in `tests/receiver_diagnostics.rs`.**
  Cover all three recurring bugs without leaking any private canary:
  - Bug (a) no response: malformed HTTP framing logs reason; unknown route logs `route_not_found`; SMS unregistered route 404 logs reason; `verify_twilio`/`verify_resend` failure logs exact reason enum (clock skew vs signature mismatch vs missing header) without secrets; memory/DB dedup logs `deduplicated` instead of `accepted`; `CompletionArtifactError` logs category; `provider_attempt` logs HTTP status / missing credential var name / curl exit class; `agent_session_stop_hook.py` & `agent_session_start_hook.py` & `receiver_observation_bridge.py` write content-free diagnostic records to `~/.cache/brain/logs/<date>T00-00-00__hook__<ws>__daily.log` on early exit/rejection without printing to stdout/stderr or leaking `BRAIN_RECEIVER_JOB_TOKEN`.
  - Bug (b) never submitted to frontend: `active.rs` emits `category=pending` ONCE on entry instead of repeating on every tick (regression test ticks 20 times and asserts `pending` count == 1!); launch/resume-fallback/attachment-error/post-spawn-abort log exact reasons.
  - Bug (c) queue stops: `claim_next_receiver_run` logs blocked-queue cause (`has_ready_restart`, `has_live_receiver_claim`, `recovery_head_blocking`, `expired_post_spawn`) ONCE per state transition (zero noise on empty queue and zero repeat flood on steady state!); orphaned tab block and server shutdown cause (`signal` / `control_shutdown_now` / `lease_expired` / `watchdog_timeout`) are logged; server publishes `server/active-log.json` and logs its run log path into `server.log`.
  Run `cargo test --release --test receiver_diagnostics` and verify FAIL.

- [ ] **Step 2 (GREEN): Instrument Shared HTTP Server & Delivery (`src/server/**`, `src/command/server/**`).**
  - Publish `~/.cache/brain/server/active-log.json` on server startup/rotation and remove on shutdown; write server run log path into `server.log` on start; trigger 6-hour background retention + `server.log` rotation in server loop.
  - Add typed `SignatureVerifyFailure` enum in `security.rs` and log failure reason (never secret/signature bytes).
  - Log `RequestError::Malformed`/`TooLarge`, `Route::NotFound` (redacted path class), SMS 404, unavailable-email 503 causes, Resend fetch IO errors (and fix hint to `resend_full_access_api_key`), `IgnoredEvent` source, and memory/DB dedup.
  - Log exact shutdown trigger in `lifecycle/process.rs`, election decisions, corrupt `process.json`/`election.lock`, control-server operations & `HeartbeatWorker` errors.
  - Instrument `delivery/provider_attempt.rs`, `delivery/executor.rs`, `provider.rs` (bounded 2 KiB sanitized curl stderr mapped to safe error class, HTTP status, missing var name, latency ms, full vs disconnected executor), strictly respecting `task_three_assertions` taint rules and 400-line ceiling!
  - Log receiver CLI operations (`setup`, `set`, `start`, `stop`, `enablement`, `hooks`, `killall`, `habits`).

- [ ] **Step 3 (GREEN): Instrument Durable Receiver State (`src/state/**`).**
  - Create `src/state/receiver/store/diag.rs` with compact content-free logging helpers + process-global deduplicated state-transition logger (so blocked FIFO/recovery claims emit once per `(workspace, reason)` transition and reset when clear).
  - Instrument all silent `Ok(None)`/`Ok(false)` guards across `claim/{next,recovery}`, `claim.rs`, `observation.rs`, `session.rs`, `completion/transaction.rs` (also fixing `answer_ready` vs `terminal` lifecycle event accuracy), `reconciliation.rs` (`RequeuePreAcceptance` + retry schedule), `reconciliation/{terminal,cleanup,spawned_cleanup}`, `delivery/{claim,result,reconciliation}`, `answer_cleanup.rs`, `control.rs`, `work_summary.rs`, `database.rs`, `session_store.rs`.
  - Verify EVERY file under `src/state/receiver/**` stays <= 400 non-blank production lines (splitting any file that exceeds 380 lines along a real seam, never `part_<digits>.rs`).

- [ ] **Step 4 (GREEN): Instrument TUI Receiver Runtime & Delivery Service (`src/tui/receiver/**`, `src/tui/app_brain/receiver/**`, `src/tui/state/services/receiver_*.rs`).**
  - Create `src/tui/app_brain/receiver/diag.rs` (no concrete frontend names, no snapshot field names, no private values) for compact edge-triggered & structured diagnostics.
  - Fix `active.rs:109` tick flood (edge-triggered `pending` logging).
  - Log all 9 `CompletionArtifactError` categories in `artifact.rs`, all silent aborts/retries/cleanups in `dispatch.rs`, `attachments.rs`, `attachment_dispatch.rs`, `launch.rs`, `resume.rs`, `launch_effects.rs`, `active/terminal.rs`, `recovery.rs`, `recovery_launch/**`, `answer_cleanup.rs`, `shutdown.rs`, `control.rs`, `receiver_delivery.rs`, `receiver_start_notice.rs`.
  - Keep `src/tui/app_brain/receiver/diagnostic.rs` free of all forbidden substrings and keep every file <= 400 production lines!

- [ ] **Step 5 (GREEN): Instrument Hooks & Frontend Plugins (`scripts/*.{py,js,ts}`).**
  - Add content-free daily hook logger (`~/.cache/brain/logs/<YYYY-MM-DD>T00-00-00__hook__<workspace>__daily.log`, dir `0o700`, file `0o600`, `O_APPEND` + `flock`, best-effort) to `agent_session_start_hook.py`, `agent_session_stop_hook.py`, `receiver_observation_bridge.py`, `opencode_brain_plugin.js`, and `pi_brain_extension.ts`.
  - Log all session rotations, stop completions, observation acceptances/completions, and EVERY early exit/error/timeout using ONLY finite event/reason codes, frontend name, exit codes, and exception classes (never prompts, responses, paths, or `BRAIN_RECEIVER_JOB_TOKEN`).
  - Fix `agent_session_stop_hook.py` to capture exit code/reason from `receiver_observation_bridge.py` instead of blind `DEVNULL`.
  - Fix `pi_brain_extension.ts:54-89` dead-code error reporting.

- [ ] **Step 6: Verify & commit.**
  Run ALL privacy, boundary, module-structure, hook, server, and receiver tests:
  ```sh
  cargo test --release --test receiver_diagnostics --test receiver_observation_privacy --test agent_registry_boundary --test module_structure --test hook_integration --test stop_hook_actor --test server_lifecycle --test opencode_plugin --test tui_receiver_dispatch_architecture --test tui_receiver_runtime_architecture
  cargo clippy --release --all-targets -- -D warnings
  ```
  Commit: `feat(receiver): add bulletproof end-to-end diagnostic logging across server, state, TUI, and hooks`

---

### Task 5: TUI Lifecycle, `AgentController`, All Four Frontends, `PtyPane` & Skill Sessions Instrumentation

**Files:**
- Modify: `src/tui/runtime/{mod,builder,terminal,tick,legacy}.rs`, `src/tui/singleton.rs`, `src/tui/event_loop/setup/mod.rs`, `src/tui/state/status.rs`, `src/tui/{search_view,tree_view}.rs`, `src/tui/share/{mod,worker}.rs`, `src/tui/task_mutation/{app,worker}.rs`, `src/tui/app_actions/{entry_commands,receiver,triage}.rs`, `src/tui/app_brain/{launch,lifecycle}.rs`, `src/tui/app_manual_session/{launch,lifecycle,restore}.rs`, `src/tui/state/brain/sessions/{manual,skill}.rs`, `src/tui/app_skill_session/lifecycle.rs`, `src/skill_session/signal.rs`, `src/agent/controller/mod.rs`, `src/agent/command_probe.rs`, `src/agent/observation.rs`, `src/agent/{claude,codex,opencode,pi}.rs`, `src/agent/claude/{probe,instructions,session_registry,transcript}.rs`, `src/agent/codex/{instructions,sessions}.rs`, `src/agent/opencode/{probe,probe/runner,instructions,session}.rs`, `src/agent/pi/{probe,sessions}.rs`, `src/pty_pane.rs`
- Create: `tests/agent_and_tui_logging.rs`

- [ ] **Step 1 (RED): Write failing tests in `tests/agent_and_tui_logging.rs`.**
  - `AgentController` launch/shutdown/start_new_session logs frontend, plan kind (`fresh`/`resume`), duration, and failure/rollback causes without leaking secrets or configured command paths.
  - `command_probe` logs probe name, elapsed ms, exit code / timeout without leaking configured command strings.
  - `StatusState::set_error` automatically logs the error message to `logging::log`.
  - `skill_session::signal::read_signal` logs malformed JSON / IO errors instead of silently returning `None`.
  - `TuiRuntime` writes `active-logs.json` on startup, updates it on rotation/child-log registration, removes it on clean shutdown, and triggers non-blocking background retention cleanup.
  Run `cargo test --release --test agent_and_tui_logging` and verify FAIL.

- [ ] **Step 2 (GREEN): Instrument TUI runtime, sidecar pointer, retention schedule, and UI error paths.**
  - `tui/runtime/builder.rs`: log every startup stage with elapsed `ms` and error cause; log `SessionStore::reap_dead_locks` count/error; register `logging::set_on_session_change` to update `active-logs.json`; write initial `active-logs.json`; register active server log from `server/active-log.json` and runner log from `sync-v2/active-log.json`; spawn non-blocking background retention cleanup via `retention::spawn_background_cleanup_if_due`.
  - `tui/runtime/tick.rs`: periodically (6h interval) trigger `spawn_background_cleanup_if_due`; refresh server/runner `active-log.json` when generations/PIDs change (detecting server/runner restarts so old ones get `ended_at` and new ones enter `session_files()`); log rollover/reload errors.
  - `tui/runtime/mod.rs` & `event_loop/setup/mod.rs`: log shutdown start/stages/duration/errors; remove `active-logs.json` and clear `set_on_session_change` on shutdown; never drop `run_result` error when `shutdown()` also fails (log both!).
  - `tui/runtime/terminal.rs`, `tui/singleton.rs`, `tui/runtime/legacy.rs`: log terminal acquire/restore, kitty fallback reason, stale singleton PID reclamation, watcher disconnect/spawn failures.
  - `tui/state/status.rs`: log inside `StatusState::set_error`.
  - `search_view.rs`, `tree_view.rs`, `share/**`, `task_mutation/**`, `app_actions/{entry_commands,receiver,triage}.rs`: log all previously swallowed opener/trash/PDF/DB/walk/clipboard/worker-disconnect errors (edge-triggered where polled!).

- [ ] **Step 3 (GREEN): Instrument `AgentController`, all 4 frontends, `PtyPane`, manual sessions & skill sessions.**
  - `agent/controller/mod.rs`: log `ensure_available` failure, `launch` start/plan/duration/outcome/rollback, `shutdown` duration/outcome, `start_new_session` result, `resume_candidate_exists` result.
  - `pty_pane.rs`: log spawn (size, env key count, PID; never env values!), spawn error, child exit code/signal/wait error, reader error + bytes read, writer/resize/send errors, shutdown kill/timeout.
  - `agent/command_probe.rs` & `{claude,codex,opencode,pi}/**`: log probe timing/exit-code/timeout/failure causes (keeping configured commands redacted!), instruction prep failures/timings, resume-candidate rejection reasons, and `agent/observation.rs` SQLite errors.
  - `app_brain/{launch,lifecycle}.rs`, `app_manual_session/**`, `app_skill_session/lifecycle.rs`, `skill_session/signal.rs`: log manual session restore summary, launch/transition/close/rename/rollback errors, skill session launch, `WorkspaceSyncBusy` deferral, unmet `require` count, malformed signal JSON / IO error, and cleanup failures.

- [ ] **Step 4: Verify & commit.**
  Run:
  ```sh
  cargo test --release --test agent_and_tui_logging --test opencode_acceptance --test opencode_smoke --test workspace_capabilities --test agent_access_adapter --test agent_registry_boundary --test tui_state_aggregates_architecture --test tui_construction_boundary
  cargo clippy --release --all-targets -- -D warnings
  ```
  Commit: `feat(agent,tui): add comprehensive lifecycle, frontend, PTY, and skill-session logging`

---

### Task 6: Sync (v2 & Legacy v1), Startup & Workspace Migrations, Bootstrap, Skills & Installer Logging

**Files:**
- Create: `crates/brain-sync/src/log.rs`
- Modify: `crates/brain-sync/src/{lib,config,lease}.rs`, `crates/brain-sync/src/runner/{mod,serve,election,requests,failure}.rs`, `crates/brain-sync/src/remote/daemon/{mod,spawn,verify}.rs`, `crates/brain-sync/src/transfer/{mod,stop}.rs`, `crates/brain-sync/src/genesis/mod.rs`, `crates/brain-sync/src/client/lease.rs`, `crates/brain-sync/src/repair/own_head.rs`, `crates/brain-sync/src/materialize/document/recover.rs`, `crates/brain-sync/src/capture/first_sight.rs`
- Modify: `src/sync/v2/{runner,watch,client,config}.rs`, `src/sync/v2/command/{sync,setup,protect,repair,conflicts/mod}.rs`, `src/sync/v2/migrate/legacy_copies.rs`, `src/sync/v2/table/rules.rs`, `src/tui/sync_engine/{app,protect,receiver,source}.rs`
- Modify: `src/sync/{trigger,lock,watch,periodic,current,follow,counters,journal}.rs`, `src/sync/run/mod.rs`, `src/sync/csv_sync/{operation,transport,metadata}.rs`, `src/sync/conflicts/mod.rs`, `src/sync/command/{mod,resolve}.rs`, `src/sync/setup/**`, `src/command/sync.rs`, `src/tui/app_sync.rs`
- Modify: `src/startup_migration/{mod,lifecycle,sync_engine,job_socket_cutover,invocation,receive}.rs`, `src/startup_migration/skill_refresh/target.rs`, `src/migration/{coordinator,legacy_join,users,steps}.rs`, `src/workspace/{bootstrap,bootstrap/selection,bootstrap/bootstrap_helpers,initialize,initialize/engine_seed,read_only}.rs`, `src/skills/{mod,reconcile,plugin,extension,embed}.rs`, `src/skills/install_transaction/**`
- Modify: `install.sh`, `run.sh`
- Create: `tests/sync_and_migration_logging.rs`

- [ ] **Step 1 (RED): Write failing tests in `tests/sync_and_migration_logging.rs` and `crates/brain-sync` unit tests.**
  - `brain-sync`: `LogSink` receives structured lines on runner start/stop, pass start/finish, step failure/backoff, transfer retry/cancel, and `rcd.log` rotates when exceeding threshold.
  - `src/sync/v2/runner.rs`: publishes `sync-v2/active-log.json` while serving and removes it on exit; spawns 6-hour background retention cleanup.
  - Legacy v1 `sync`: `trigger.rs` logs child exit code; `csv_sync` logs download/upload failure instead of silently returning `None`.
  - `startup_migration::run_current()` emits migration version + step logs into the active run log.
  - `install.sh`: writes `~/.cache/brain/logs/*__install__global__p*.log` with mode `0600` on real install/upgrade/downgrade, and creates ZERO log files on `--help` or invalid args.
  Run `cargo test --release --test sync_and_migration_logging --test install_script --test startup_migration` and verify FAIL.

- [ ] **Step 2 (GREEN): Add zero-dependency `LogSink` to `crates/brain-sync` and instrument the v2 engine.**
  - Create `crates/brain-sync/src/log.rs` (`pub type LogSink = Arc<dyn Fn(&str) + Send + Sync>;`, `noop_sink()`, `log_line(&LogSink, ...)`, no new crate dependencies).
  - Thread `log: LogSink` (defaulting to `noop_sink()` so existing constructors/tests stay clean) through `Config`/runner/serve/election/requests/failure/transfer/genesis/daemon/lease/repair/materialize/capture.
  - Rotate `rcd.log` before spawning `rclone rcd` if `rcd.log` exceeds 10 MiB.
  - Wire `Arc::new(|line| crate::logging::log(line))` in `src/sync/v2/runner.rs` and v2 command entry points; publish `sync-v2/active-log.json` + background 6h retention cleanup in `runner.rs`.
  - Instrument `src/sync/v2/{watch,client,config,command/*,migrate/*,table/rules}.rs` and `src/tui/sync_engine/{app,protect,receiver,source}.rs` (edge-triggered on polled status/source reads).

- [ ] **Step 3 (GREEN): Instrument legacy v1 sync (`src/sync/**`, `src/command/sync.rs`, `src/tui/app_sync.rs`).**
  - Log child exit code/signal in `trigger.rs` reaper.
  - Log `lock.rs` acquisition/reap/heartbeat/IO failures, `watch.rs` `notify::Error`, `periodic.rs` spawn failures, `current.rs`/`follow.rs`/`journal.rs` errors.
  - Log `run/mod.rs` spawn `io::Error`, exact exit code/signal, and failure stderr (never secrets!).
  - Instrument `csv_sync/{operation,transport,metadata}.rs`, `counters.rs`, `conflicts/mod.rs`, `command/{mod,resolve}.rs`, `setup/**`, and `tui/app_sync.rs:177` reload error.

- [ ] **Step 4 (GREEN): Instrument startup migrations, workspace migrations, bootstrap, skills & installer.**
  - `startup_migration/**`: log from/to versions, each migration step start/duration/result/error, state-write failure, `sync_engine` skipped registry/block, `lifecycle` fallback, `invocation` timeout.
  - `migration/**`: log coordinator phases, backup/journal/schema transition steps and errors.
  - `workspace/**`: log workspace selection, readiness checks, fallback/repair decisions, empty-workspace seeding.
  - `skills/**`: log `install_transaction` start/commit/rollback/recovery, reconcile per-workspace outcomes, unreadable plugin/extension errors.
  - `install.sh`: after parsing valid non-help args, open `~/.cache/brain/logs/<YYYY-MM-DD>T<HH-MM-SS>__install__global__p$$.log` (dir `0700`, file `0600` via `umask 077`), record version detection, upgrade/downgrade branch, build status, `__refresh-workspace-skills` / `__migrate` exit codes, and final install outcome; leave `--help` and invalid-arg paths 100% side-effect free!
  - `run.sh`: log rebuild failure status cleanly to stderr (and update stale plan-protocol comment).

- [ ] **Step 5: Verify & commit.**
  Run:
  ```sh
  cargo test --release -p brain-sync
  cargo test --release --test sync_and_migration_logging --test install_script --test startup_migration --test sync_workspace_paths --test sync_workspace_identity --test multi_workspace_acceptance
  cargo clippy --release --all-targets -- -D warnings
  ```
  Commit: `feat(sync,migrations,installer): add comprehensive logging across brain-sync, v1 sync, migrations, and install.sh`

---

### Task 7: Merge Parallel Work, Docs Contract, Version Bump (`0.113.0`) & Full Verification

**Files:**
- Modify: `Cargo.toml`, `Cargo.lock` (bump `0.112.78` -> `0.113.0`)
- Modify: `README.md`, `docs/architecture.md`, `docs/features.md`, `docs/keybindings.md`, `docs/integrations.md`, `docs/data-model.md`, `docs/config.md`, `docs/decisions.md`, `docs/testing.md`, `tests/workspace_docs.rs`

- [ ] **Step 1: Merge Tasks 2, 3, 4, 5, 6 branches cleanly into `jpsyx/feat-bulletproof-logging` and delete temporary child worktrees/branches.**

- [ ] **Step 2: Bump crate version to `0.113.0` in `Cargo.toml` and refresh `Cargo.lock`.**

- [ ] **Step 3: Update all documentation per `AGENTS.md` and `tests/workspace_docs.rs`.**
  - Update `README.md`, `docs/architecture.md`, `docs/features.md`, `docs/keybindings.md`, `docs/integrations.md`, `docs/data-model.md`, `docs/config.md`, `docs/decisions.md`, `docs/testing.md`:
    - Document `~/.cache/brain/logs/` location, filename format (`<YYYY-MM-DD>T<HH-MM-SS>__<role>__<workspace>__p<pid>[__r<part>].log`), 10 MiB rotation, `active-logs.json` sidecar, 10-day + 500 MiB retention rationale and non-blocking 6-hour cleanup schedule, and `WorkspacePaths::logs_dir` remaining reserved/unused.
    - Document `Copy current log path` and `Search brain logs` palette commands and modals (including width/wrapping, multi-file session list, and SSH/tmux OSC 52 + local `pbcopy` clipboard).
    - Document `brain logs path`, `brain logs list`, `brain logs search`, and backwards-compatible `brain logs [FILE] [--copy]`.
    - Document `brain-sync` `LogSink`, daily hook log, early startup-migration logging, and `install.sh` logging.
    - Clean up stale fragments in `docs/integrations.md:2106-2108` and `docs/decisions.md:2209-2211`.
  - Update `tests/workspace_docs.rs:111-115` to assert `"Active run logs live under \`~/.cache/brain/logs/\`"` and ``"`WorkspacePaths::logs_dir` is reserved and unused"``.
  - Grep the entire diff against `main` for any personal paths, hostnames, tooling names, or em dashes.

- [ ] **Step 4: Run full verification gates.**
  ```sh
  cargo test --release
  cargo clippy --release --all-targets -- -D warnings
  ```
  Commit: `docs(logging): update docs contract and bump version to 0.113.0`
