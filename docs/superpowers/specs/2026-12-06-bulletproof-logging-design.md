# Bulletproof Logging Design

**Status:** Approved for implementation
**Date:** 2026-12-06
**Target version:** `0.113.0` (additive user-visible logging features, palette actions, and CLI commands)

---

## 1. Problem and Goal

Make Brain's logging bulletproof for diagnosing production bugs from log files alone, and make handing the right log file to an agent effortless from both the TUI and CLI.

### Recurring bugs that logs alone must make diagnosable

1. **A receiver does not respond to an incoming SMS or email.**
   Today: HTTP server `logging::log` calls land in `/tmp/<ts>-<server-pid>.log` instead of `~/.cache/brain/server/server.log`; malformed requests, `404` unknown routes, unregistered-TUI SMS `404`s, unavailable-email `503`s, and signature failure reasons log nothing; Resend fetch curl IO errors are swallowed; memory/DB deduplication still logs `"accepted"`; Python/JS/TS lifecycle hooks and plugins emit zero logs to Brain; `artifact.rs` discards all nine `CompletionArtifactError` variants via `.ok().flatten()`; `provider_attempt.rs` has zero logging of HTTP status, curl exit code, missing credential names, or malformed acknowledgements; and `receiver_delivery.rs` never logs worker disconnects, reservation failures, or stale results.
2. **A received message is never submitted to the frontend (brain panel agent).**
   Today: freshness gate waits on active push sync return silently; attachment staging/validation errors are dropped; `launch.rs` has silent `Ok(None)`/`Lost`/`Ok(false)` aborts and swallowed retry/cleanup calls; `launch_effects.rs` kills newly spawned agents on post-spawn CAS misses without logging; `AgentController` and all four frontend adapters plus `PtyPane` have almost zero logging (only one log call across all of `src/agent/` and `src/pty_pane.rs`); `receiver_observation_bridge.py` silently rejects `UserPromptSubmit`; and `active.rs` floods the run log with `category=pending` on every single TUI tick, evicting real launch events out of the recent-log window.
3. **The receiver queue stops being processed.**
   Today: `claim_next_receiver_run` has five silent `Ok(None)` exits and `claim_receiver_recovery_run` has seven; an orphaned receiver tab in `self.brain` silently blocks all claims forever; `recovery.rs` and `recovery_launch/effects/cleanup.rs` silently defer cleanup fences forever; `HeartbeatWorker` swallows RPC failures before recovery; and `server/lifecycle/process.rs` never logs which trigger caused the shared server to exit.

### Secondary gaps audited and covered in scope

- **Volatile, anonymous log location:** `src/logging.rs` writes `/tmp/<rfc3339-nanos>-<pid>.log`, so logs disappear on reboot, mix unrelated runs together, lack workspace and process role in the filename, and have no rotation or cleanup.
- **Pre-init blind window and unlogged fatal exits:** `startup_migration::run_current()`, `recover_interrupted_pull()`, `__migrate`, `__refresh-workspace-skills`, and `install.sh` run with no file logger, and `main.rs::exit_with_error` never logs the fatal error before exiting.
- **Blind subsystems:** `crates/brain-sync` (v2 sync engine) has zero logging interface; legacy v1 CSV sync (`operation.rs`, `transport.rs`, `metadata.rs`), `sync/lock.rs`, `sync/watch.rs`, `workspace/bootstrap`, `migration/`, `skills/install_transaction`, `skill_session/`, `tui/runtime/`, `search_view.rs`, and `tree_view.rs` swallow errors silently.
- **No easy log-path handoff over SSH/tmux or historical log search:** `open_target.rs` only runs local `pbcopy`; there is no palette command or modal to copy the active session's exact log path(s), no palette log search picker, and `brain logs` lacks `path`, `list`, and `search`.

---

## 2. Approach Selection

| Area | Options considered | Chosen approach and rationale |
| --- | --- | --- |
| Log directory | (A) Keep `/tmp`; (B) Per-workspace `~/.cache/brain/workspaces/<uuid>/logs/`; (C) Machine-wide `~/.cache/brain/logs/` | **(C) `~/.cache/brain/logs/`** (mode `0o700`, files `0o600`; temp fallback only when `HOME` is unset). Survives reboot, captures pre-bootstrap/server/migration/installer logs that have no workspace UUID, enables O(1) cross-workspace search and retention cleanup, and keeps `WorkspacePaths::logs_dir` cleanly documented as reserved/unused. |
| Workspace in filename when init runs before bootstrap | (A) Delay `logging::init` until after bootstrap; (B) Open with `global` and atomically rename on `bind_workspace` | **(B) Early init + atomic POSIX rename on `bind_workspace`.** Eliminates the startup-migration and bootstrap blind window while keeping one inode per run and putting the canonical workspace slug in every workspace-scoped filename. |
| Session multi-file discovery (`brain logs path` & TUI modal) | (A) Pick newest file in `~/.cache/brain/logs/`; (B) Track exact open/rotated/child files in `LOGGER` + PID-verified workspace `active-logs.json` sidecar | **(B) Exact in-process session registry + PID-verified sidecar.** Guarantees the TUI always reports the file it is actually writing to (plus rotated segments and session-owned server/runner/hook logs) and lets `brain logs path` resolve a live TUI without guessing from mtimes. |
| Clipboard transport | (A) Always `pbcopy`; (B) Always OSC 52; (C) Environment-aware local (`pbcopy` / Linux clipboard) vs OSC 52 (with tmux option check & DCS passthrough) | **(C) Environment-aware dispatch with honest outcome reporting.** Local macOS stays on `pbcopy` (preserving existing CLI behavior); SSH (`SSH_CONNECTION`/`SSH_TTY`) or tmux (`TMUX`) uses OSC 52 via `/dev/tty` with tmux passthrough when enabled, and reports honestly when disabled or unavailable. |
| `crates/brain-sync` logging | (A) Add `tracing`/`log` dependency; (B) Zero-dependency `LogSink` callback (`Arc<dyn Fn(&str) + Send + Sync>`) | **(B) Zero-dependency `LogSink` callback** (default no-op). Preserves the repo's small dependency footprint and keeps `crates/brain-sync` decoupled from Brain internals. |
| Retention window | (A) 30 days; (B) 7 days; (C) 10 days + 500 MiB cap | **(C) 10 days + 500 MiB cap, 10 MiB per-file rotation, 6-hour non-blocking sweep.** Covers a full 7-day week plus a 3-day weekend/holiday buffer, avoids 30-day clutter, and bounds disk usage even under runaway logging. |

---

## 3. Core Logging Architecture (`src/logging/`)

Split the 529-line `src/logging.rs` into focused submodules under `src/logging/`:

| Module | Responsibility |
| --- | --- |
| `src/logging/mod.rs` | Public API (`init`, `init_with`, `bind_workspace`, `log`, `log_error`, `log_receiver_lifecycle`, `path`, `session_files`, `register_related_file`, `mark_related_file_ended`, `set_stdout_enabled`, `redact_argv`, `Guard`, panic hook). |
| `src/logging/naming.rs` | `ProcessRole`, workspace slug sanitization, filename builder and pure parser, daily hook log path builder, logs-dir resolver (`~/.cache/brain/logs`). |
| `src/logging/writer.rs` | `Logger`: `0o700` dir / `0o600` `create_new` open, collision retry, 10 MiB rotation, atomic `bind_workspace` rename, `SessionLogFile` history, write-error recovery + dropped-line counter, mutex poison recovery. |
| `src/logging/index.rs` | Pure + thin-IO scanner over `~/.cache/brain/logs/`, `LogFileEntry` model, multi-word search/filter, and PID-verified `active-logs.json` / `server/active-log.json` / `sync-v2/active-log.json` readers and writers. |
| `src/logging/retention.rs` | Non-blocking retention sweep (10 days, 500 MiB cap, 6-hour `.last-cleanup` stamp, symlink-safe regular-file-only deletion, active-file protection) and `server.log` size-rotation archive helper. |
| `src/logging/error_fmt.rs` | Single-line full cause-chain formatter (`format_error_chain`) and central `redact_argv`. |
| `src/logging/export.rs` | Existing bounded 2,000-line / 256 KiB recent-log exporter (unchanged contract). |
| `src/logging/receiver_lifecycle.rs` | Existing content-free `ReceiverLifecycleEvent` types (unchanged contract). |

### 3.1 Filename format

```text
<YYYY-MM-DD>T<HH-MM-SS>__<role>__<workspace>__p<pid>[__r<part>].log
```

- **Roles (`ProcessRole`):**
  - `tui`: persistent shell (`brain`, interactive `brain tasks ...`, `brain tasks search`)
  - `server`: shared HTTP server (`brain server run`)
  - `runner`: sync v2 background runner (`brain sync __runner`)
  - `cli`: short-lived CLI commands
  - `migration`: installer migrations and workspace skill refreshes (`__migrate`, `__refresh-workspace-skills`)
  - `hook`: daily append log for Python/JS/TS lifecycle hooks (`<YYYY-MM-DD>T00-00-00__hook__<workspace>__daily.log`)
  - `install`: installer script runs (`install.sh`)
- **Workspace slug:** lowercase ASCII `[a-z0-9-]`, max 48 chars, fallback `"global"`.
- **Collision & rotation:**
  - Opening retries `__r001`..`__r999` on `AlreadyExists`.
  - When bytes written in the active segment reach `10 MiB` (`10 * 1024 * 1024`, injectable for unit tests), `Logger` writes `logging rotating next=<filename> bytes=<n> part=<next>`, closes the old segment, stamps its `ended_at`, opens `<now_ts>__<role>__<workspace>__p<pid>__r<part:03>.log` (starting at `r002`, mode `0o600`), writes `logging continued from=<prev> part=<part> version=<ver>`, appends to `session_files`, and triggers an optional update callback (used by TUI/server/runner to refresh their `active-log*.json` sidecar).
- **Atomic workspace binding:** `logging::bind_workspace(canonical_name)` renames the open log file if its workspace slug changed (e.g. `global` or alias -> canonical workspace name), updates the active `SessionLogFile` path in memory, and logs `workspace bound name=<canonical> id=<uuid>`. On rename failure, keeps writing to the original FD and logs the failure.

### 3.2 Early init, read-only preservation, panic hook, and fatal errors

- `src/main.rs` classifies `ProcessRole` and tentative workspace slug from `Cli`, then calls `logging::init_with(...)` **before** `recover_interrupted_pull()` and `startup_migration::run_current()` for ordinary runs.
- **Read-only probes preserved:** `is_read_only_status(&cli)` and read-only `Cmd::Logs` invocations (`path`, `list`, `search`, `open`, `<file> [--copy]`) do **not** create a run log file. For `Cmd::Logs` with `--verbose` on non-data-stdout forms (`<file> --copy`, `open`), `logging::set_stdout_enabled(true)` still mirrors diagnostic lines to stdout so existing CLI error-logging tests pass without polluting `~/.cache/brain/logs/`.
- `InternalMigration` (`__migrate`) and `RefreshWorkspaceSkills` (`__refresh-workspace-skills`) initialize logging best-effort with `role = Migration`, `stdout = false`.
- `skills::repair::run` moves `logging::init_with` ahead of `run_current_with_refresh` while still passing the init `Result` into `finish_report` so `RepairReport.logger_error` stays exact.
- `logging::init_with` installs a chained panic hook that logs panic location and payload to the run log (redacting no more than needed, never panicking recursively) so panics in background threads (watchers, delivery worker, HTTP workers, task workers) are recorded.
- `main.rs::exit_with_error` calls `brain::logging::log_error("fatal exit", error)` before dropping `log_guard`.
- `Logger` recovers from mutex poisoning (`.unwrap_or_else(PoisonError::into_inner)`), tracks dropped lines on IO error, attempts directory/file recovery once, and emits `logging write_recovered dropped_lines=<n> last_error=<err>` once writes succeed again.

### 3.3 Session multi-file registry & sidecar pointers

A running session tracks a `Vec<SessionLogFile>` in `Logger`:
```rust
pub struct SessionLogFile {
    pub path: PathBuf,
    pub role: ProcessRole,
    pub workspace: String,
    pub started_at: DateTime<Local>,
    pub ended_at: Option<DateTime<Local>>,
    pub is_current: bool,
}
```
What enters this list for a TUI session:
1. The TUI's own initial file and every rotated segment (`is_current = true` only on the active segment; previous segments have `ended_at = Some(...)`).
2. Shared HTTP server log file(s): the server publishes `~/.cache/brain/server/active-log.json` (`{ generation, pid, started_at, current_path, files }`, mode `0o600`, cleaned up on shutdown; `process.json` stays untouched to preserve `#[serde(deny_unknown_fields)]`). Whenever the TUI connects to or reconnects after a server restart, it reads `active-log.json`, marks any prior server entry's `ended_at`, and registers the active server log file(s).
3. Sync v2 runner & detached legacy sync child log file(s): the runner publishes `~/.cache/brain/workspaces/<uuid>/sync-v2/active-log.json` (`{ pid, started_at, current_path }`, mode `0o600`); detached legacy sync receives `BRAIN_LOG_PATH` pre-reserved by parent or registers via spawn tracking. When the TUI starts or observes a runner restart, it registers the runner log file in `session_files`.
4. Workspace hook daily log (`<YYYY-MM-DD>T00-00-00__hook__<workspace>__daily.log`): included dynamically when reading `session_files()` if the file exists, is non-empty, and has `mtime >= session_started_at`.

The TUI mirrors its `session_files` to `~/.cache/brain/workspaces/<uuid>/active-logs.json` (mode `0o600`, atomically replaced on startup, rotation, and child-log registration; removed on clean shutdown). `brain logs path` validates `pid` liveness before trusting `active-logs.json`.

### 3.4 Automatic non-blocking retention cleanup

- **Retention policy:** Delete finished `.log` files in `~/.cache/brain/logs/` older than **10 days** (`mtime`), and enforce a **500 MiB** total size cap (deleting oldest finished `.log` files first if exceeded).
- **Rationale (documented in `docs/decisions.md` and `docs/features.md`):** 10 days covers a full 7-day calendar week plus a 3-day weekend/holiday buffer so an intermittent receiver or sync issue noticed days later is still diagnosable, while avoiding 30-day disk bloat and keeping log search fast. Paired with 10 MiB per-file rotation and the 500 MiB safety cap, a runaway log loop cannot fill disk even inside the 10-day window.
- **Schedule (never blocks Brain):**
  - Throttled via `~/.cache/brain/logs/.last-cleanup` `mtime` at **6-hour** intervals (`CLEANUP_INTERVAL = 6h`).
  - Long-lived processes (TUI startup + 6-hour tick, shared server startup + 6-hour loop, sync v2 runner startup + 6-hour loop) spawn a detached background thread (`brain-log-cleanup`) so startup, UI ticks, and HTTP/sync loops never wait on filesystem cleanup.
  - Short-lived non-read-only CLI commands check `.last-cleanup` only if > 24 hours stale and cap deletions at 50 files per run so cleanup stays sub-5ms.
  - Shared server also checks `~/.cache/brain/server/server.log` on the same 6-hour cadence; if it exceeds 10 MiB, rotates it under lock into `~/.cache/brain/logs/<ts>__server__global__p<pid>__r000.log` so `server.log` never grows unboundedly and ages out under the 10-day rule.
- **Safety invariants:** Regular `.log` files directly inside `~/.cache/brain/logs/` only; never follow symlinks; never delete any file currently active in `LOGGER`, referenced by a live `active-logs.json`/`active-log.json`, or modified within the last 5 minutes; log summary only when `deleted > 0` or `errors > 0`.

---

## 4. Smart Clipboard (`src/clipboard.rs` re-exported via `src/open_target.rs`)

Pure environment + tmux capability classifier + thin IO transport:

### 4.1 Pure backend selection (`select_clipboard_backend`)
Inputs: `ClipboardEnv { ssh_connection, ssh_tty, tmux, term, wayland_display, display, os }` and (when inside tmux) `TmuxClipboardCaps { allow_passthrough: Option<String>, set_clipboard: Option<String> }`.

1. `is_ssh = ssh_connection.non_empty || ssh_tty.non_empty`.
2. `in_tmux = tmux.non_empty`.
3. If `is_ssh || in_tmux`:
   - If `term == Some("dumb")`: `Unavailable("TERM=dumb does not support OSC 52 clipboard")`.
   - If `in_tmux`:
     - `allow_passthrough` in `["on", "all"]` -> `Osc52TmuxPassthrough` (`\x1bPtmux;\x1b\x1b]52;c;<base64>\x07\x1b\\` written to `/dev/tty`).
     - Else `set_clipboard` in `["on", "external"]` -> `Osc52Direct` (`\x1b]52;c;<base64>\x07` written to `/dev/tty`).
     - Else if both explicitly `"off"` -> `Unavailable("tmux clipboard is disabled (allow-passthrough=off, set-clipboard=off); enable one in tmux.conf")`.
     - Else (tmux options could not be probed) -> `Osc52TmuxPassthroughUnverified` (attempts DCS passthrough to `/dev/tty` and reports honestly that tmux passthrough was attempted without verifying tmux options).
   - Else (`is_ssh` without tmux): `Osc52Direct` (`\x1b]52;c;<base64>\x07` written to `/dev/tty`).
4. Else (local session):
   - macOS -> `Pbcopy` (`pbcopy` stdin pipe, checking exit status).
   - Linux/other Unix -> `WlCopy` if `WAYLAND_DISPLAY` set, else `Xclip`/`Xsel` if `DISPLAY` set, else `Osc52Direct` if `/dev/tty` writable, else `Unavailable`.

### 4.2 Honest error & size reporting
- OSC 52 payload limit: `MAX_OSC52_RAW_BYTES = 74_000` (~98.7 KiB base64). Paths are < 1 KiB and always fit; if a 256 KiB recent-logs excerpt exceeds this over SSH/tmux, fail honestly with a clear message telling the user to use `Copy current log path` or `Open brain logs as text file`.
- If `/dev/tty` cannot be opened in OSC 52 mode (e.g., headless script over SSH), fail honestly (`"No controlling terminal (/dev/tty) available for OSC 52 clipboard"`).
- Return `Result<ClipboardReport>` (`backend`, human label e.g. `"pbcopy"`, `"OSC 52"`, `"OSC 52 (tmux passthrough)"`, `"OSC 52 (tmux clipboard)"`), while keeping `open_target::copy_to_clipboard` / `copy_text_to_clipboard` as compatible wrappers that call the new module!

---

## 5. TUI Command Palette Actions, Modals & Logs View Fixes

### 5.1 New `GlobalAction` variants and palette catalog
Add two new global palette commands (no direct shortcuts, always listed from every main view, preserving the parent-set invariant):

| `GlobalAction` | Palette label | Catalog placement |
| --- | --- | --- |
| `GlobalAction::CopyCurrentLogPath` | `"Copy current log path"` | Views and layout, right after `ShowBrainLogs` |
| `GlobalAction::SearchBrainLogs` | `"Search brain logs"` | Views and layout, right after `CopyCurrentLogPath` |

Existing commands (`ShowBrainLogs`, `OpenBrainLogs`, `CopyBrainLogs`, `ShowReceiverServerLogs`) keep their exact labels and behavior (and `CopyBrainLogs` / `CopyPath` automatically benefit from the smart SSH/tmux clipboard).

### 5.2 Modal 1: `Overlay::LogPath(LogPathModalState)`
- Opened by `GlobalAction::CopyCurrentLogPath`.
- Reads `logging::session_files()` (refreshed with any current session server/runner/hook files).
- **Immediate copy on open:** Copies the current TUI log file's exact path (the segment with `is_current == true`) via `clipboard::copy_path(...)` and stores the honest `CopyStatus::{Copied { method }, Failed { reason }}` inside `LogPathModalState`.
- **Single-file layout:** Shows the clipboard status line, role + workspace + start time (`HH:MM:SS - now`), and the full path on **one line**.
- **Multi-file layout** (when `files.len() > 1` due to rotation or session child logs): Lists every file in a human-readable list (newest/current first, current TUI log selected by default and badged `[current]`), showing date (if different from today), time range (`HH:MM:SS - HH:MM:SS` or `HH:MM:SS - now`), process role, workspace, and full path on one line.
- **Width rule (pure function `log_path_modal_width(term_width, longest_line_width)`):**
  - Computes exact width needed to show the full path on one line (`longest_line_width + horizontal_chrome`), clamped to `term_width.saturating_sub(2)` (or `term_width` on tiny terminals). **No arbitrary 70/80-column cap.**
  - Wraps path lines ONLY when `longest_line_width + horizontal_chrome > term_width` (when the terminal is genuinely too narrow).
- **Captive keys (`src/tui/handlers/log_path.rs`):**
  - `j`/`k`/`↑`/`↓`/`g`/`G`/`1`..`9`: select file (in multi-file mode)
  - `Enter` / `c`: copy highlighted file's path to clipboard and update status banner honestly
  - `o`: open highlighted file in text editor (`open_text_file`)
  - `v`: close modal and open highlighted file in the TUI Logs view
  - `Esc` / `q` / `Ctrl+C`: close modal

### 5.3 Modal 2: `Overlay::LogSearch(LogSearchState)`
- Opened by `GlobalAction::SearchBrainLogs`.
- Calls `logging::index::discover_logs(&logs_dir, &active_paths)` to load all `.log` files in `~/.cache/brain/logs/`, newest first.
- Live-filtering search input (`> `) using pure multi-word case-insensitive matching across date (`YYYY-MM-DD`, `today`, `yesterday`), time range, role, workspace, filename, and PID.
- Columns per row: `YYYY-MM-DD  HH:MM-HH:MM  role       workspace       size` (active runs show `HH:MM-now` and `[active]`).
- Preview bar at the bottom of the modal shows the full path of the currently highlighted log file plus action hints (`Enter: view  •  ^O: open in editor  •  ^Y: copy path  •  Esc: close`) and honest inline copy/open feedback!
- Captive keys (`src/tui/handlers/log_search.rs`):
  - Normal characters, `Backspace`, `Ctrl+U`, `Ctrl+W`: edit filter query (never hijacked by single-letter commands!)
  - `↑`/`↓`, `Ctrl+J`/`Ctrl+K`, `Ctrl+N`/`Ctrl+P`, `PgUp`/`PgDn`: navigate
  - `Enter`: close modal and open highlighted log file in the TUI Logs view
  - `Ctrl+O`: open highlighted log file in the system text editor
  - `Ctrl+Y` (and `Alt+C`): copy highlighted log file's full path via smart clipboard and show honest feedback in the modal footer (or error banner on failure)
  - `Esc` / `Ctrl+C`: close modal

### 5.4 Logs view fixes (`src/tui/logs_view.rs`, `src/tui/event_loop/run.rs`)
- Fix cycling into `MainView::Logs` via `Ctrl+L`/`Ctrl+H`: when entering `MainView::Logs`, if `shell.logs_view()` is `None`, automatically load the current run log (`LogsView::load(LogKind::Brain, log_path)`) so it never renders blank.
- Extend `LogsView` to store the displayed file's path/label in its title bar (so viewing a historical log picked from `Search brain logs` or `Copy current log path` clearly shows which file is displayed, and viewing `LogKind::Receiver` uses bounded tail reading instead of unbounded `fs::read_to_string`).
- Keep `handle_logs_key(shell: &mut ShellState, code: KeyCode, ctrl: bool) -> bool` exact signature intact (pinned by `tests/tui_state_aggregates_architecture/encapsulation.rs`).

### 5.5 TUI architecture guard compliance
- Zero new fields on `App`, `AppContext`, `ShellState`, `BrainPanelState`, `AppServices`, `StatusState`, or `TasksState`. Both new modals live exclusively inside `Overlay::{LogPath, LogSearch}` (`App.overlay: Option<Overlay>`).
- Update `src/tui/overlay/mod.rs` (`Overlay`, `ModalInput`, `modal_input_target`, tests), `src/tui/event_loop/modal_route.rs`, `src/tui/draw/mod.rs`, `src/tui/action/global.rs`, `src/tui/palette/command/{catalog,naming}.rs`, and `src/tui/app_actions/global.rs`.
- No wildcard imports (`use super::*`, `use crate::tui::*`) in production `src/tui/**`.

---

## 6. CLI Parity (`brain logs ...`)

Expand `src/cli/logs.rs` and split `src/command/logs.rs` into `src/command/logs/{mod,path,list,interactive}.rs`, keeping `BootstrapPolicy::None` (pinned by `tests/log_export.rs`) and full backwards compatibility with `brain logs <FILE> [--copy]`:

| Command | Behavior | Stdout | Stderr | Exit |
| --- | --- | --- | --- | --- |
| `brain logs path [-w <ws>] [--role <role>] [--all] [--copy] [--json]` | Resolves live session log(s) via PID-verified `active-logs.json` / `server/active-log.json` / `sync-v2/active-log.json`, falling back to latest matching file in `~/.cache/brain/logs/`. | Clean path(s) (one per line) or JSON only. | Themed fallback note / clipboard result or `❌ ... \n  ⚠️ ...` error. | 0 on found (+ copy ok), 1 on none or copy error |
| `brain logs list [QUERY...] [-w <ws>] [--role <role>] [--days <n>] [--limit <n>] [--json]` (alias `ls`) | Lists/filters `~/.cache/brain/logs/` (date, time range, role, workspace, size, path). Unfiltered on human TTY opens interactive ratatui `/dev/tty` selector (`↑/↓`/`j/k`, bold-green selection, `/` live filter, `Enter` details, `c` copy path, `o` open editor, `q`/`Esc` quit). Filtered, piped, `--json`, or `NO_COLOR` prints and exits. | Table or JSON only. | Progress/empty message. | 0 on >= 1 match, 1 on 0 matches |
| `brain logs search [QUERY...] [same flags]` | Shares the exact same engine as `list` (`list` and `search` accept identical filters and flags; bare `search` on human TTY starts with live filter input focused!). | Table or JSON only. | Progress/empty message. | 0 on >= 1 match, 1 on 0 matches |
| `brain logs [FILE] [--copy]` / `brain logs open <FILE> [--copy]` | Backwards-compatible open-in-editor or copy-recent-2000-lines. Bare `brain logs` on TTY opens interactive list; non-TTY fails with usage hint. | Empty (`--verbose` mirrors diagnostic log lines as tested). | Themed progress/result/error. | 0 on ok, 1 on error |

Global `-w`/`--workspace` is threaded from `dispatch.rs` into `command::logs::run(&args, cli.workspace.as_deref())`, resolved read-only via `RegistryStore::load_readable` so `brain logs` still works when a workspace is misconfigured or broken.

---

## 7. Comprehensive Logging Audit Remediation

### 7.1 Privacy and structural invariants (must hold on every edit)

1. **Zero secrets or message content in logs:** Never log credentials, API keys, webhook secrets, phone numbers, email addresses, message bodies, prompts, answers, transcripts, or raw `BRAIN_RECEIVER_JOB_TOKEN`.
2. **Preserve `ReceiverLifecycleEvent` (`src/logging/receiver_lifecycle.rs`):** Keep its exact content-free/identity-free format and emit it ONLY after committed transactions (never on rejected transitions).
3. **Preserve `src/tui/app_brain/receiver/diagnostic.rs`:** Never introduce forbidden substrings (`token`, `prompt`, `body`, `message`, `response`, `sender`, `recipient`, `credential`, `path`, `url`, `uri`, `host`, `address`, `snapshot`, `transcript`).
4. **Preserve `tests/agent_registry_boundary.rs`:** Never write concrete frontend names or raw snapshot field names in `src/tui/receiver/**`, `src/tui/app_brain/receiver/**`, or `src/tui/state/services.rs`.
5. **Preserve `tests/receiver_observation_privacy*`:** Never derive `Debug` or delegate `Debug` on protected receiver/agent/reply types; never use `format_args!`/`eprintln!`/`println!`/`dbg!` with tainted private identifiers in scanned receiver/delivery modules; never print private canaries or `BRAIN_RECEIVER_JOB_TOKEN` from hooks.
6. **Respect the 400 non-blank production-line budget** (`tests/module_structure/receiver_modules.rs`) on every file under `src/state/receiver/**`, `src/server/delivery/**`, `src/tui/state/services/receiver_*.rs`, and `src/tui/app_brain/receiver/**`. Add thin shared logging helpers (`src/state/receiver/store/diag.rs`, `src/tui/app_brain/receiver/diag.rs`) and split any file approaching ~360 production lines along real seams (never `part_<digits>.rs`).
7. **Zero tight-loop noise:** Every log emitted inside a tick/poll loop (`claim_next_receiver_run`, `claim_receiver_recovery_run`, `active.rs` `category=pending`, `recovery.rs` deferrals, `dispatch.rs` orphan-tab / freshness / disabled checks, `sync_engine_status` poll) MUST be edge-triggered (log on state entry/change, or deduplicated with a state key), never once-per-50ms tick.

### 7.2 Subsystem instrumentation map

1. **Shared HTTP server & webhook ingress (`src/server/**`):**
   - `lifecycle/{process,election,state}.rs`: publish `server/active-log.json` on start, log run log path into `server.log`, log `background` flag, log exact shutdown cause (`signal`, `control_shutdown_now`, `lease_expired`, `watchdog_timeout`, `io_error`), log election decisions (`Reuse`/`Start`/`WaitForWinner`/port fallback/stale cleanup/protocol mismatch/starter early exit), log corrupt `process.json` or `election.lock` instead of silent `.ok()?`.
   - `control/{server.rs,server/listener.rs,server/shared_request.rs,receiver_authority.rs,heartbeat.rs,client.rs}`: log control operations (`Register`, `BackgroundStart`, `Unregister`, `RefreshEnabled`, `StaleGeneration`, deadline rejections, lease expiry/revocation, codec failures) and `HeartbeatWorker` error/recovery transitions to both run log and content-free `server.log`.
   - `http_workers.rs`, `http/request.rs`, `request.rs`, `security.rs`: log worker accept/read/write errors + remaining worker count; log `Malformed`/`TooLarge` with concrete framing reason instead of silent `continue`; log `Route::NotFound` (method + redacted route class, never raw ingress token); log local route errors; log SMS/email 404 route miss and `unavailable_email_response` 503 causes; give `verify_twilio`/`verify_resend` a typed failure reason enum (`MissingHeader`, `InvalidTimestamp`, `ClockSkew`, `InvalidBase64Secret`, `InvalidSignatureFormat`, `SignatureMismatch`) and log the reason (never secrets/headers); log Resend fetch `curl` IO error cause and fix misleading `resend_full_access_api_key` hint; distinguish `IgnoredEvent` cache hit vs non-received webhook event; log memory & DB deduplication (`receiver job deduplicated source=memory|db`) instead of falsely logging `"accepted"`.
   - `delivery/{provider_attempt.rs,executor.rs}` & `provider.rs`: log delivery attempt start (`channel`, `provider`, `attempt`), missing credential env var **name**, preflight category, curl exit code + sanitized curl failure class (capture bounded curl stderr up to 2 KiB and map to safe transport category: DNS, TLS, timeout, connect-refused, or reset; never raw bodies/URLs/tokens), HTTP status code, Resend 409 subtype, malformed ack JSON reason, elapsed `ms`, and executor `reserve` full vs worker-dead + worker exit.
   - `receiver/attachments.rs` & `reply/receipt.rs`: log attachment download/validation error categories and freshness/DB error causes.

2. **Durable receiver state (`src/state/receiver/**`, `src/state/database.rs`, `src/state/session_store.rs`):**
   - Add `src/state/receiver/store/diag.rs` with content-free structured diagnostic helpers + an in-memory deduplication key tracker so recurring blocked-queue checks log once per state transition.
   - Instrument `store/claim/{next,recovery}.rs` (all 5 + 7 silent `Ok(None)` guards when work exists), `store/claim.rs` (`prepare_launch`, `record_launch_retry` with retry count/next `retry_at`/exhaustion, `renew_claim`), `store/observation.rs` (`commit_launch` CAS miss, `apply_observation_set` exact failed predicate), `store/session.rs`, `store/completion/transaction.rs` (exact `None` cause + accurate `answer_ready` vs `terminal` lifecycle event), `store/reconciliation.rs` (`RequeuePreAcceptance` transition + retry schedule) & `reconciliation/{terminal,cleanup,spawned_cleanup}.rs`, `store/delivery/{claim,result,reconciliation}.rs` (claim, `io_started` CAS miss, `Stale` cause, malformed/pre-spawn repair counts), `store/answer_cleanup.rs`, `store/control.rs`, `state/database.rs` (dead-lock reap + SQLite errors), and `state/session_store.rs` (SQLite errors).

3. **TUI receiver runtime & delivery service (`src/tui/receiver/**`, `src/tui/app_brain/receiver/**`, `src/tui/state/services/receiver_*.rs`):**
   - Fix `active.rs:109` tick flood: edge-trigger `category=pending` logging so it emits once per state/phase change instead of every 50ms tick.
   - Instrument `dispatch.rs` & `recovery_launch/claim.rs` (edge-triggered logs for disabled state change, start-notice deferral, orphaned-tab claim block, claim renewal failure, freshness wait on push sync, recovery hold failure).
   - Instrument `attachments.rs` & `attachment_dispatch.rs` (preserve & log exact validation/download error category, spawn/disconnect/retry).
   - Instrument `launch.rs`, `resume.rs`, `launch_effects.rs` (launch plan/prompt-bytes/attachment-count/duration, resume->fresh fallback reason, all silent aborts and retry/cleanup swallows, post-spawn kill causes, active tab transition).
   - Instrument `artifact.rs` & `active/terminal.rs` (log all 9 `CompletionArtifactError` variants by category, log `terminal.rs` silent `None` reasons and store/cleanup/shutdown errors).
   - Instrument `recovery.rs`, `recovery_launch.rs`, `effects/{activation,cleanup}.rs`, `pre_spawn_cleanup.rs`, `answer_cleanup.rs`, `shutdown.rs`, `control.rs`, `services/receiver_delivery.rs`, and `services/receiver_start_notice.rs`.

4. **Hooks & frontend plugins (`scripts/*.{py,js,ts}`):**
   - Add content-free daily hook logger (`~/.cache/brain/logs/<YYYY-MM-DD>T00-00-00__hook__<workspace>__daily.log`, dir `0o700`, file `0o600`, `O_APPEND` + `flock`, best-effort never failing the hook) to `agent_session_start_hook.py`, `agent_session_stop_hook.py`, `receiver_observation_bridge.py`, `opencode_brain_plugin.js`, and `pi_brain_extension.ts`.
   - Log all key transitions (session rotation, stop completion publish, observation accepted/completed) and EVERY silent exit/rejection/error/timeout using ONLY finite event/reason codes, frontend name, exit codes, and exception class names (ZERO private content, ZERO paths, ZERO `BRAIN_RECEIVER_JOB_TOKEN`, ZERO stdout/stderr leakage).
   - Capture bounded exit code/reason from `receiver_observation_bridge.py --require-write` inside `agent_session_stop_hook.py` instead of blind `DEVNULL` rollback.
   - Fix `pi_brain_extension.ts:54-89` dead-code error handler so hook failures are actually logged.

5. **TUI lifecycle, `AgentController`, all 4 frontends, `PtyPane`, and skill sessions:**
   - `tui/runtime/{builder,terminal,mod,tick}.rs`, `tui/singleton.rs`, `tui/event_loop/{setup/mod,run}.rs`: startup stage timings + errors, `reap_dead_locks` result, kitty keyboard enhancement fallback, stale singleton PID reclamation, shutdown stages/timings, preserve both `run_result` and `shutdown` errors, slow-tick (> 250ms) warnings, refresh/rollover errors.
   - `tui/state/status.rs`: log inside `StatusState::set_error` so no UI error banner goes unlogged; also log swallowed opener/trash/PDF/DB/walk/worker-disconnect errors across `search_view.rs`, `tree_view.rs`, `app_actions/**`, `share/**`, `task_mutation/**`, and `app_manual_session/**`.
   - `agent/controller/mod.rs`, `agent/command_probe.rs`, `agent/{claude,codex,opencode,pi}/**`, `agent/observation.rs`, `pty_pane.rs`: log launch start/plan/duration/outcome/rollback, shutdown duration/outcome, PTY spawn/PID/exit-code/signal/read-error/write-error/resize-error, probe timing/exit-code/timeout (redacting configured command strings!), instruction prep errors, resume-candidate rejection reasons, and ownership-check SQLite errors.
   - `tui/app_skill_session/lifecycle.rs` & `skill_session/signal.rs`: log launch, `WorkspaceSyncBusy` deferral, manual/auto close, unmet `require` count, malformed signal JSON / IO error, and cleanup errors.

6. **Sync (v2 & v1), startup migrations, workspace migrations, bootstrap, skills, and installer:**
   - `crates/brain-sync`: add zero-dependency `LogSink` (`Arc<dyn Fn(&str) + Send + Sync>`, default no-op) threaded through `Engine`, `Runner`, `Remote`/`Daemon`, `Transfer`, `Lease`, and `Board`; log runner lifecycle, election retries, request intake/errors, pass durations/counts, backoff transitions, transfer retries/cancellations/errors, daemon lifecycle/cleanup errors, `ps` probe failures, head parse failures, and rotate `rcd.log` if > 10 MiB on daemon spawn.
   - `src/sync/v2/**` & `src/tui/sync_engine/**`: wire `logging::log` into `brain-sync`'s `LogSink`, publish `sync-v2/active-log.json`, log `runner::acquire` errors, `watch.rs` actual `notify::Error`, `client.rs` enqueue/stop, CLI command outcomes, and edge-triggered TUI status/source errors.
   - Legacy v1 `src/sync/**` & `src/tui/app_sync.rs`: log child exit status in `trigger.rs` reaper, `lock.rs` errors/reaps/heartbeat, `watch.rs` `notify::Error`, `run/mod.rs` spawn error/exit code/failure stderr, production CSV sync (`csv_sync/{operation,transport,metadata}.rs`) download/upload/parse/merge/rollback failures, `counters.rs`, `conflicts/mod.rs`, `journal.rs`, `current.rs`, `follow.rs`, `periodic.rs`, `setup/**`, `resolve.rs`, and `app_sync.rs:177` reload error.
   - `src/startup_migration/**`, `src/migration/**`, `src/workspace/**`, `src/skills/**`: log migration from/to versions, per-step timing & errors, state-write failure, `skills/repair.rs` real startup error, workspace migration coordinator phases, bootstrap selection/fallback/repair decisions, and `skills/install_transaction` commit/rollback/recovery.
   - `src/command/server/**`: log `receiver` setup/set/start/stop/enablement/hook-install/rollback/killall actions.
   - `install.sh` & `run.sh`: `install.sh` writes an owner-only (`0600`) installer log to `~/.cache/brain/logs/<ts>__install__global__p<pid>.log` (skipping `--help` and invalid-arg early exits so help/errors stay side-effect free); `run.sh` logs rebuild failures cleanly.

---

## 8. Testing Strategy and Documentation Updates

### Red/Green TDD coverage
- **Core logging (`src/logging/` + `tests/`):** filename formatting/parsing, workspace slug sanitization, collision retries, 10 MiB (injected-threshold) rotation + multi-file session history, atomic `bind_workspace` rename, write-error recovery + poison recovery, panic-hook capture, fatal `exit_with_error` log capture, 10-day + 500 MiB retention cleanup (symlink safety, active-file protection, 6-hour throttle, `server.log` rotation).
- **Clipboard (`src/clipboard.rs` + `tests/`):** pure environment/tmux matrix (`local macOS`, `SSH_CONNECTION`, `SSH_TTY`, `TMUX` with `allow-passthrough=on`, `allow-passthrough=all`, `set-clipboard=on`, both `off`, probe-unavailable, `TERM=dumb`, OSC 52 size limit), exact OSC 52 and tmux DCS passthrough byte encoding, honest failure reporting, and existing `tests/log_export_process.rs` `pbcopy` contract preserved.
- **TUI modals & palette (`src/tui/` + `tests/`):** `log_path_modal_width` (wide terminal fits full path on one line; narrow terminal wraps cleanly), single-file vs multi-file modal rendering and navigation (`j`/`k`, `1..9`, `Enter`/`c`, `o`, `v`, `Esc`), `LogSearch` live filtering across date/time/role/workspace/filename + `Enter`/`Ctrl+O`/`Ctrl+Y`/`Esc`, Logs view auto-load on `Ctrl+L`/`Ctrl+H`, parent-set and shortcut-parity invariants.
- **CLI (`tests/log_cli.rs` + updated `tests/log_export.rs`, `tests/log_export_process.rs`, `tests/verbose_cli.rs`, `tests/receiver_setup_security.rs`, `tests/status_read_only.rs`, `tests/sync_engine/tui.rs`):** `brain logs path [--all] [--copy] [--json]`, live PID-verified `active-logs.json` resolution vs finished-log fallback, `brain logs list` / `search` filtering, `--json`, exit 1 on 0 matches, side-effect-free `--help`, and updated `~/.cache/brain/logs/` assertions.
- **Diagnostics & privacy (`tests/`):** end-to-end tests proving logs capture (a) webhook 404/malformed/signature-reason/Resend-fetch-error/dedup/artifact-error/provider-HTTP-status, (b) launch/resume/freshness/attachment/agent-probe/PTY-exit without `category=pending` tick flood, and (c) blocked-queue/orphan-tab/cleanup-fence/server-shutdown-cause, plus full `tests/receiver_observation_privacy*`, `tests/agent_registry_boundary.rs`, `tests/module_structure.rs`, `tests/tui_*_architecture*`, and `tests/workspace_docs.rs` passing green.

### Documentation & version bump
- Bump `Cargo.toml` and `Cargo.lock` to **`0.113.0`**.
- Update `README.md`, `docs/architecture.md`, `docs/features.md`, `docs/keybindings.md`, `docs/integrations.md`, `docs/data-model.md`, `docs/config.md`, `docs/decisions.md`, and `docs/testing.md` (and clean up stale fragments in `docs/integrations.md` and `docs/decisions.md`).
- Zero personal paths, hosts, or tooling names anywhere in the diff.
