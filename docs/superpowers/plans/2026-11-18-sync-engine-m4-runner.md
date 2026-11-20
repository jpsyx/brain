# Sync Engine M4: Runner and Scheduling Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Read sections 2 to 5 of [the master plan](2026-11-18-sync-engine.md) first. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One background runner per workspace keeps local and remote state fresh on its own: it captures after edits settle, polls adaptively, retries with backoff, serves durable requests from any process, and exits when nobody needs it.

**Architecture:** A pure scheduler decides what is due. A loop around `Engine::step` reads durable request rows and watcher hints, asks the scheduler, steps the engine, and writes status. One `flock` elects the runner. There is no socket and no control protocol: clients write rows and read rows. A watcher in Brain turns FSEvents into path hints.

**Tech Stack:** rusqlite, rustix (`flock`, signals), notify (FSEvents backend).

**Budget:** 7 h. **Gate:** see the end of this file.

Every unit follows the five steps stated at the top of the M1 plan.

---

### M4.1: Scheduler

**Kind:** ordinary. **Unit review:** no. **Design:** 4.7 (scheduler table).

**Files:**
- Create: `crates/brain-sync/src/scheduler.rs`, `crates/brain-sync/tests/scheduler.rs`

**Port from:** `git show e687c22d:src/sync/worker/scheduler.rs` (246 lines) and `tests/sync_v2/scheduler.rs`, `scheduler_audits.rs`, `scheduler_requests.rs`. Keep the shape: an immutable `ScheduleState`, a `ScheduleEvent` enum, and `schedule(&state, event) -> ScheduleState`, with every time passed in as a `Duration` since the runner started. Rename "audit" to "reconcile". Replace the timing rules with the ones below.

**Rules:**

| Decision | Rule |
| --- | --- |
| Capture due | After `debounce` with no new change, and at most 30 s after the first unprocessed change. At once for an explicit request. Never before a pending retry time. |
| Poll interval | 5 s during the 2 min after any activity, then 15 s until 15 min after it, then 60 s until 60 min, then 300 s. Jitter of at most a tenth of the interval is passed in with the event. |
| Activity | A local change, a poll that found remote changes, an explicit request, or the frontend count rising from zero |
| Retry | After a failed pass: 5 s, doubling to at most 300 s, plus the passed-in jitter. A success resets it. |
| Reconcile due | At runner start, on an explicit sync or repair, after a watcher overflow, and every 60 min while at least one frontend is alive |
| Exit due | No queued request, no unprocessed change, no pass running, and no frontend alive, all for 60 s |

Queries on the state: `capture_due(now)`, `poll_due(now)`, `reconcile_due(now)`, `exit_due(now)`, and `next_wake(now) -> Duration`, the time until the earliest of them. M4.2 added `retry_at() -> Option<Duration>` (for the backoff phase) and `Timing::retry`, the first retry delay (5 s from `Timing::new`; the runner tests use 10 ms).

**Tests** (`tests/scheduler.rs`, all on plain `Duration` values, no sleeping): port the archived cases that still apply, and add:

| Test | Asserts |
| --- | --- |
| `a_burst_of_changes_captures_once_after_the_debounce` | |
| `continuous_changes_still_capture_within_30_seconds` | |
| `an_explicit_request_is_due_at_once` | |
| `polling_follows_the_four_tiers` | 5 s, 15 s, 60 s and 300 s at the stated boundaries |
| `activity_resets_polling_to_the_fast_tier` | For each kind of activity |
| `failures_back_off_from_5_to_300_seconds_and_success_resets` | |
| `a_retry_time_delays_capture` | |
| `reconcile_is_due_at_start_on_overflow_and_hourly_with_a_frontend` | Not hourly without one |
| `exit_is_due_only_after_60_idle_seconds_without_a_frontend` | |
| `next_wake_is_the_earliest_deadline` | |

**Commit:** `feat(sync): add the adaptive scheduler`

---

### M4.2: Durable requests, election and the runner loop

**Kind:** ordinary. **Unit review:** yes (locking, process lifetime). **Contracts:** 5.4 (M4 tables), 5.10. **Design:** 4.7 (runner), 4.12.

**Files:**
- Create: `crates/brain-sync/src/runner/{mod,election}.rs`, `crates/brain-sync/src/client.rs`, `crates/brain-sync/src/ledger/requests.rs`, `crates/brain-sync/tests/runner.rs`
- Modify: `crates/brain-sync/src/ledger/schema.rs` (step 3: `requests`, `attempts`, `status`, `transfers`, `frontends`), `crates/brain-sync/examples/engine.rs` (`--runner` mode)

**Rules:**

*Client side.*
- Client functions open the database with the schema steps applied but without minting an identity. They never start an engine and never touch the remote.
- `enqueue` inserts one row. Its `args` column holds JSON: `{"paths": [...], "confirm_deletes": false}`.
- `ensure_runner`: when `owner()` is `None`, call `spawn` and wait up to 5 s for an owner to appear. Two clients may both spawn. The second runner fails `try_lock` and exits at once.
- `wait` polls the request row and the status every 100 ms and calls `progress` when the status changed. It returns `Done` when the row is done, `Failed(text)` as soon as a pass covering the request failed, and `TimedOut`.
- `stop_runner`: no owner, return. Otherwise enqueue `Stop` and poll `owner()` until it is `None`. At the timeout send `SIGTERM` to the recorded process, wait 2 s, then `SIGKILL`.
- `hold_open` upserts a `frontends` row for the calling process and refreshes it every 10 s from a thread. Dropping the lease deletes the row. A row older than 30 s is dead.

*Election.* `try_lock` takes a non-blocking exclusive `flock` on `<state_dir>/runner.lock`, then writes `{"pid", "started_ms", "version"}` into it. `owner` returns `None` when it can take the lock itself, and releases it at once.

*The loop.* One thread. Each tick:
1. Read request rows newer than the last one seen, and drain the hints channel into `Engine::hint`. Feed the scheduler.
2. Count live `frontends` rows and feed the scheduler.
3. A pending `Stop` request, or `options.stop` set by a signal: call `Engine::shutdown`, mark `Stop` done, return.
4. Build `Work` from what the scheduler says is due and from what the requests ask. Publish and materialize are always on.
5. `Engine::step`. On an error, record a failed attempt, feed the scheduler, and keep going.
6. A pass is the span from the step that started work to the step that reports settled. When a pass settles, every request created before it started and covered by its work is marked done. When it fails, those rows keep `done` empty and get the error in `outcome`.
7. Write `status` and `transfers` when the phase changes, and at most once a second otherwise.
8. `scheduler.exit_due`: return `Idle`.
9. Sleep `min(next_wake, options.tick)`, or 50 ms while transfers are in flight.

| Request | Work |
| --- | --- |
| `Sync` | Reconcile capture, publish, discover, materialize |
| `Publish` | Capture of the hinted paths, or a reconcile when none are given, and publish |
| `Discover` | Discover and materialize |
| `Reconcile` | Reconcile capture and publish |
| `Repair` | As `Sync`, plus the remote check M5.2 defines |

Done requests are deleted after 24 h. `attempts` keeps its newest 200 rows.

*The engine and hints.* A hinted directory is walked. A hinted path that does not exist is checked against `disk` together with every known path below it.

**Tests** (`tests/runner.rs`: the runner runs on a thread, on `MemoryRemote`, with a 5 ms tick, a 20 ms debounce and a 300 ms idle exit; every wait is for a condition with a 30 s limit):

| Test | Asserts |
| --- | --- |
| `a_request_is_served_by_a_live_runner` | |
| `a_client_that_finds_no_runner_starts_one` | `ensure_runner` returns true, then false |
| `two_runners_cannot_hold_the_lock` | The second `try_lock` is `None` |
| `the_lock_file_names_the_running_process` | |
| `a_hint_publishes_after_the_debounce` | |
| `a_change_with_no_hint_is_found_by_the_reconcile` | With a short reconcile interval. This is the dropped-event case. |
| `requests_made_during_a_pass_coalesce` | Five requests enqueued while a transfer is held are all done after at most two passes |
| `an_idle_poll_is_one_list_call_and_no_download` | Read from the remote's counters |
| `the_runner_exits_when_idle_with_no_frontend` | |
| `a_live_frontend_keeps_the_runner_alive_and_a_dead_one_expires` | |
| `a_stop_request_ends_the_runner_during_a_held_transfer` | It returns well before the hold is released |
| `stop_runner_returns_once_the_lock_is_free` | |
| `a_failed_pass_is_retried_until_it_succeeds` | With three injected failures the request ends done |
| `wait_reports_the_failure_while_the_runner_keeps_retrying` | |
| `a_request_survives_a_runner_crash` | Crash the runner with a `CrashPoint`. A new runner serves the same row. |
| `a_hinted_directory_is_walked_and_a_missing_one_is_checked_for_deletions` | |
| `killing_the_runner_process_leaves_work_for_the_next` | Process level, with the example in `--runner` mode on a local rclone remote. Skipped without rclone. |

**Docs:** add "Runner" to `docs/sync-engine.md`: the lock file, request rows, the loop, what stops it.

**Commit:** `feat(sync): add the runner, durable requests and the client`

---

### M4.3: Status

**Kind:** ordinary. **Unit review:** no. **Design:** 4.10 (`brain sync status`), Appendix B (sync journal row).

**Files:**
- Create: `crates/brain-sync/src/ledger/status.rs`
- Modify: `crates/brain-sync/src/client.rs`, `crates/brain-sync/src/runner/mod.rs`, `crates/brain-sync/tests/runner.rs`

**Port from:** `git show e687c22d:src/sync/status/model.rs` and `reader.rs`, for what a status must answer. The types are new.

**Rules:**

```rust
pub enum Phase { Idle, Capturing, Publishing, Discovering, Applying, Backoff { until_ms: i64, error: String }, Stopped }
pub struct TransferProgress { pub upload: bool, pub label: String, pub bytes: u64, pub total: Option<u64> }
pub struct Status {
    pub prepared: bool,                 // false when no ledger exists yet
    pub protocol: u32,
    pub runner: Option<RunnerInfo>,
    pub phase: Phase,
    pub last_check_ms: Option<i64>,     // last successful discover
    pub last_publish_ms: Option<i64>,
    pub last_apply_ms: Option<i64>,
    pub outbox: u64,                    // revisions waiting to publish
    pub pending: Vec<PendingRow>,
    pub conflicts: u64,
    pub transfers: Vec<TransferProgress>,
    pub apply_generation: u64,          // rises when something was installed (M4 review: at most once a second during a pass, and at its end)
}
```

- `client::status` opens the database read-only. It never creates a file, never takes the election lock, and never starts a runner. A missing database gives `prepared: false`.
- The runner maintains `conflicts` and `apply_generation` in the `status` table at the end of each pass. M4 review: also after any step of a running pass once something was installed, raising the generation at most once a second, so a long upload never hides a remote install; conflicts are recounted only when the summary is stale.
- The phase is `Stopped` when no process holds the election lock, whatever the table says.

**Tests:**

| Test | Asserts |
| --- | --- |
| `status_of_an_unprepared_workspace_creates_nothing` | The state directory stays empty |
| `status_never_starts_a_runner` | |
| `status_shows_each_phase_and_then_idle` | Observed with holds on the remote |
| `status_reports_backoff_with_the_error` | |
| `status_is_stopped_when_no_runner_holds_the_lock` | |
| `apply_generation_rises_only_when_something_was_installed` | |
| `a_held_transfer_shows_its_progress` | |
| `conflict_count_follows_restore_and_dismiss` | |

**Commit:** `feat(sync): add the read-only status model`

---

### M4.4: File watcher

**Kind:** ordinary. **Unit review:** no. **Design:** 4.7 (watcher), Appendix C (FSEvents misses changes).

**Files:**
- Create: `src/sync/v2/watch.rs`, `src/sync/v2/watch/tests.rs`
- Modify: `src/sync/v2/mod.rs`, `docs/architecture.md`

**Rules:**

```rust
pub struct WatchHandle { /* watcher, thread */ }
pub fn spawn(
    root: &Path,
    skipped: impl Fn(&brain_sync::RelPath) -> bool + Send + 'static,
    hints: std::sync::mpsc::Sender<Vec<brain_sync::RelPath>>,
    overflow: impl Fn() + Send + 'static,
) -> anyhow::Result<WatchHandle>;
```

- Uses `notify::RecommendedWatcher`, which is FSEvents on macOS, recursively on the canonicalized root. The legacy `PollWatcher` in `src/sync/watch.rs` is untouched.
- Event paths are made relative to the canonical root. Paths outside it, paths `skipped` accepts, and paths that are not valid `RelPath` values are dropped.
- Paths are batched: the thread collects for 50 ms after the first event, removes duplicates, and sends one vector.
- A rescan flag on an event, or any watcher error, calls `overflow`. M5.1 wires that to a `Reconcile` request.
- Dropping the handle stops the thread.
- The watcher decides nothing about debounce. The scheduler owns that.

**Tests** (`watch/tests.rs`, real file events, each waiting for a condition with a 30 s limit):

| Test | Asserts |
| --- | --- |
| `creating_modifying_and_deleting_a_file_each_send_its_path` | |
| `a_rename_sends_both_paths` | |
| `a_new_directory_with_files_is_hinted` | The directory or its files, so that the engine's directory walk covers it |
| `skipped_paths_send_nothing` | |
| `a_burst_of_2000_files_is_hinted_or_reports_overflow` | Every path was hinted, or `overflow` was called |
| `dropping_the_handle_stops_the_thread` | |

**Docs:** in `docs/architecture.md`, note that the v2 watcher uses the native backend and why the periodic reconcile makes that safe. Add "Watcher" to `docs/sync-engine.md`.

**Commit:** `feat(sync): watch the workspace through FSEvents`

---

## Milestone gate

- [ ] `cargo test --release --workspace` passes.
- [ ] `cargo clippy --release --workspace --all-targets -- -D warnings` passes.
- [ ] Idle CPU: run the example in `--runner` mode on an unchanged 10,000-file workspace with a local remote for 60 s and record its CPU share from `ps -o %cpu= -p <pid>` sampled every 5 s. The budget is under 0.5 percent. Record the number in `docs/sync-engine.md`.
- [ ] Contracts in the master plan match the code.
- [ ] Milestone review, one fix round.
- [ ] Progress file entry completed.
