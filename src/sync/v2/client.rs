//! What any Brain process does to a workspace's v2 runner.
//!
//! Plan unit M5.1, contract 5.10: submit a request, follow it, stop the
//! runner, read its status. Nothing here waits for a runner to start or for
//! a transfer.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use brain_sync::client::{self, RequestArgs, RequestId, RequestKind, RequestOutcome, Status};
use brain_sync::runner::owner;

use crate::sync::trigger::{DetachedSyncRequest, DetachedSyncRunner, ProcessDetachedSyncRunner};
use crate::workspace::WorkspaceContext;

/// The engine's state directory for `workspace`.
#[must_use]
pub fn state_dir(workspace: &WorkspaceContext) -> PathBuf {
    workspace.paths().sync_v2_dir()
}

/// Records a request and starts a runner when none is alive to serve it.
///
/// Never waits for the runner to appear: the request is durable, and the
/// runner reads it once it holds the lock.
///
/// # Errors
///
/// When the request cannot be recorded, or no runner is alive and one
/// cannot be started. A recorded request stays for the next runner.
pub fn submit(
    workspace: &WorkspaceContext,
    kind: RequestKind,
    args: &RequestArgs,
) -> Result<RequestId> {
    submit_with(workspace, kind, args, &ProcessDetachedSyncRunner)
}

/// [`submit`], starting a runner through `spawner`.
///
/// # Errors
///
/// As [`submit`].
pub fn submit_with(
    workspace: &WorkspaceContext,
    kind: RequestKind,
    args: &RequestArgs,
    spawner: &dyn DetachedSyncRunner,
) -> Result<RequestId> {
    let state = state_dir(workspace);
    let id = client::enqueue(&state, kind, args)
        .inspect_err(|error| {
            crate::logging::log(format!(
                "sync v2 client: enqueue {} for {} failed: {error:#}",
                kind.as_str(),
                workspace.name().as_str()
            ));
        })
        .with_context(|| format!("recording a {} request", kind.as_str()))?;
    crate::logging::log(format!(
        "sync v2 client: enqueue {} request {} for {} paths={}",
        kind.as_str(),
        id.0,
        workspace.name().as_str(),
        args.paths.len()
    ));
    let served = owner(&state)?.is_some() && !client::runner_exiting(&state)?;
    if spawn_due(served, started_ago(&state)) {
        let pid = spawner
            .spawn(runner_request(workspace))
            .inspect_err(|error| {
                crate::logging::log(format!(
                    "sync v2 client: starting a runner for {} failed: {error}",
                    workspace.name().as_str()
                ));
            })
            .context("starting the sync runner")?;
        record_start(&state, pid);
        crate::logging::log(format!(
            "sync v2: started runner pid={pid} for {} request {}",
            kind.as_str(),
            id.0
        ));
    }
    Ok(id)
}

/// How long a runner this process started has to take the lock before a
/// later request from the same process starts another: the runner's own wait
/// for an exiting predecessor. One command that submits twice (the startup
/// `Sync`, then a task hint) starts one runner.
const START_WINDOW: Duration = Duration::from_secs(5);

/// The runners this process started: state directory, when, and process.
static STARTED: Mutex<Vec<(PathBuf, Instant, u32)>> = Mutex::new(Vec::new());

/// Whether a request needs a runner started: none serves the directory and
/// this process did not start one within [`START_WINDOW`].
fn spawn_due(served: bool, started_ago: Option<Duration>) -> bool {
    !served && started_ago.is_none_or(|ago| ago >= START_WINDOW)
}

fn started_ago(state: &Path) -> Option<Duration> {
    let started = STARTED.lock().unwrap_or_else(PoisonError::into_inner);
    started
        .iter()
        .find(|(dir, ..)| dir == state)
        .map(|(_, at, _)| at.elapsed())
}

fn record_start(state: &Path, pid: u32) {
    let mut started = STARTED.lock().unwrap_or_else(PoisonError::into_inner);
    started.retain(|(dir, ..)| dir != state);
    started.push((state.to_path_buf(), Instant::now(), pid));
}

/// True while the runner process this process last started for `state`
/// is `alive`: it may not hold the lock yet, since a runner goes through
/// Brain's whole start-up first, which can take longer than the engine's
/// 5 s orphan limit on a loaded machine (M5.10).
fn runner_starting(state: &Path, alive: &dyn Fn(u32) -> bool) -> bool {
    let started = STARTED.lock().unwrap_or_else(PoisonError::into_inner);
    started
        .iter()
        .find(|(dir, ..)| dir == state)
        .is_some_and(|(.., pid)| alive(*pid))
}

/// True while process `pid` exists. The spawner reaps its children, so an
/// ended runner does not linger as a zombie.
fn process_alive(pid: u32) -> bool {
    i32::try_from(pid)
        .is_ok_and(|pid| nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok())
}

/// The detached child that serves `workspace`'s runner: the recipe of
/// `sync::trigger::spawn_detached_sync`, with the hidden runner command.
#[must_use]
pub fn runner_request(workspace: &WorkspaceContext) -> DetachedSyncRequest {
    DetachedSyncRequest {
        args: vec![
            "--workspace".to_owned(),
            workspace.name().as_str().to_owned(),
            "sync".to_owned(),
            "__runner".to_owned(),
        ],
        env: vec![
            ("BRAIN_WORKSPACE_ID".to_owned(), workspace.id().to_string()),
            (crate::workspace::STRICT_ENV.to_owned(), "1".to_owned()),
        ],
    }
}

/// Follows request `id` until it is done, failed, or `timeout` passed,
/// calling `progress` whenever the status changes.
///
/// # Errors
///
/// When the ledger cannot be read or the request does not exist.
pub fn follow(
    workspace: &WorkspaceContext,
    id: RequestId,
    timeout: Duration,
    progress: &mut dyn FnMut(&Status),
) -> Result<RequestOutcome> {
    let state = state_dir(workspace);
    let starting = || runner_starting(&state, &process_alive);
    client::wait_starting(&state, id, timeout, &starting, progress)
}

/// What the pass that served request `id` did; `None` while it waits.
///
/// # Errors
///
/// When the ledger cannot be read.
pub fn served_counts(
    workspace: &WorkspaceContext,
    id: RequestId,
) -> Result<Option<brain_sync::runner::PassCounts>> {
    client::served_counts(&state_dir(workspace), id)
}

/// Stops `workspace`'s runner, if one is alive.
///
/// # Errors
///
/// When the runner did not stop.
pub fn stop(workspace: &WorkspaceContext, timeout: Duration) -> Result<()> {
    crate::logging::log(format!(
        "sync v2 client: stop the runner of {} (timeout {timeout:?})",
        workspace.name().as_str()
    ));
    let result = client::stop_runner(&state_dir(workspace), timeout);
    match &result {
        Ok(()) => crate::logging::log(format!(
            "sync v2 client: stop completed for {}",
            workspace.name().as_str()
        )),
        Err(error) => crate::logging::log(format!(
            "sync v2 client: stop for {} failed: {error:#}",
            workspace.name().as_str()
        )),
    }
    result
}

/// Asks `workspace`'s runner to stop and returns at once. Returns whether a
/// runner was asked.
///
/// One `Stop` request naming the runner that holds the lock now, the
/// request `stop_runner` makes first, with no wait and no signal. The TUI
/// calls it on its UI thread when the binding leaves the engine (M7.6 B2),
/// and reads the status to see it go.
///
/// # Errors
///
/// When the lock cannot be probed or the request cannot be recorded.
pub fn ask_stop(workspace: &WorkspaceContext) -> Result<bool> {
    let state = state_dir(workspace);
    let Some(runner) = owner(&state).inspect_err(|error| {
        crate::logging::log(format!(
            "sync v2 client: ask_stop probing the runner of {} failed: {error:#}",
            workspace.name().as_str()
        ));
    })?
    else {
        crate::logging::log(format!(
            "sync v2 client: ask_stop for {} found no runner",
            workspace.name().as_str()
        ));
        return Ok(false);
    };
    let args = RequestArgs {
        runner: Some(runner.started_ms),
        ..RequestArgs::default()
    };
    let id = client::enqueue(&state, RequestKind::Stop, &args)
        .inspect_err(|error| {
            crate::logging::log(format!(
                "sync v2 client: ask_stop recording the stop request failed: {error:#}"
            ));
        })
        .context("recording a stop request")?;
    crate::logging::log(format!(
        "sync v2 client: ask_stop recorded stop request {} for runner pid={} of {}",
        id.0,
        runner.pid,
        workspace.name().as_str()
    ));
    Ok(true)
}

/// True when a runner serves the state directory `state`. Read-only.
///
/// # Errors
///
/// When the lock cannot be probed.
pub fn runner_alive_at(state: &Path) -> Result<bool> {
    Ok(owner(state)?.is_some())
}

/// Stops the runner of the state directory `state`, and any runner that
/// took its place, until none is alive or `timeout` passed (clarification
/// C9: the installer must find no runner at all).
///
/// # Errors
///
/// When a runner is still alive after `timeout`.
pub fn stop_all_at(state: &Path, timeout: Duration) -> Result<()> {
    let deadline = Instant::now() + timeout;
    while let Some(runner) = owner(state)? {
        anyhow::ensure!(
            Instant::now() < deadline,
            "the sync runner of {} did not stop",
            state.display()
        );
        client::stop_runner(state, deadline.saturating_duration_since(Instant::now()))?;
        // A runner lets go of the election lock before its process ends, and
        // the installer next takes the invocation lock that process holds.
        wait_gone(runner.pid, deadline, &process_alive)?;
    }
    Ok(())
}

/// Waits until process `pid` is gone.
///
/// # Errors
///
/// When it is still alive at `deadline`.
fn wait_gone(pid: u32, deadline: Instant, alive: &dyn Fn(u32) -> bool) -> Result<()> {
    while alive(pid) {
        anyhow::ensure!(
            Instant::now() < deadline,
            "the stopped sync runner (process {pid}) did not exit"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// `workspace`'s sync status. Read-only: starts nothing, creates nothing.
///
/// # Errors
///
/// When the ledger exists and cannot be read.
pub fn status(workspace: &WorkspaceContext) -> Result<Status> {
    client::status(&state_dir(workspace))
}

/// How request `id` ended, or `None` while it waits. Never waits and
/// starts nothing.
///
/// # Errors
///
/// When the ledger or the request row cannot be read.
pub fn outcome(workspace: &WorkspaceContext, id: RequestId) -> Result<Option<RequestOutcome>> {
    let outcome = client::wait(&state_dir(workspace), id, Duration::ZERO, &mut |_| {})?;
    Ok((outcome != RequestOutcome::TimedOut).then_some(outcome))
}

/// `workspace`'s open conflicts. Read-only, like [`status`].
///
/// # Errors
///
/// When the ledger exists and cannot be read.
pub fn conflicts(workspace: &WorkspaceContext) -> Result<client::ConflictList> {
    client::conflicts(&state_dir(workspace))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use brain_sync::ledger::Board;
    use brain_sync::runner::try_lock;

    use super::*;

    #[derive(Default)]
    struct Recorder(Mutex<Vec<DetachedSyncRequest>>);

    impl DetachedSyncRunner for Recorder {
        fn spawn(&self, request: DetachedSyncRequest) -> std::io::Result<u32> {
            self.0.lock().expect("the recorder").push(request);
            Ok(4242)
        }
    }

    fn workspace(home: &std::path::Path) -> WorkspaceContext {
        WorkspaceContext::new(
            home,
            crate::workspace::WorkspaceId::parse("e806258e-491a-436d-9db4-a5ca9903e0d4")
                .expect("a UUID"),
            crate::workspace::WorkspaceName::parse("family").expect("a name"),
            &home.join("family"),
            "pablo",
            home,
        )
        .expect("a context")
    }

    #[test]
    fn the_runner_is_spawned_with_the_documented_command_line() {
        let home = tempfile::tempdir().expect("a home");
        let workspace = workspace(home.path());
        let spawner = Recorder::default();

        let id = submit_with(
            &workspace,
            RequestKind::Sync,
            &RequestArgs::default(),
            &spawner,
        )
        .expect("submitted");

        let requests = spawner.0.lock().expect("the recorder").clone();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].args,
            ["--workspace", "family", "sync", "__runner"]
        );
        assert_eq!(
            requests[0].env,
            [
                (
                    "BRAIN_WORKSPACE_ID".to_owned(),
                    "e806258e-491a-436d-9db4-a5ca9903e0d4".to_owned()
                ),
                ("BRAIN_REQUIRE_WORKSPACE".to_owned(), "1".to_owned()),
            ]
        );
        let rows = Board::open(&state_dir(&workspace))
            .expect("the ledger")
            .open_requests(0)
            .expect("the requests");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, id.0);
        assert_eq!(rows[0].kind, "sync");
    }

    #[test]
    fn a_live_runner_is_not_spawned_again() {
        let home = tempfile::tempdir().expect("a home");
        let workspace = workspace(home.path());
        let spawner = Recorder::default();
        let _lock = try_lock(&state_dir(&workspace), "test")
            .expect("the lock")
            .expect("free");

        submit_with(
            &workspace,
            RequestKind::Publish,
            &RequestArgs::default(),
            &spawner,
        )
        .expect("submitted");

        assert!(spawner.0.lock().expect("the recorder").is_empty());
    }

    #[test]
    fn two_submits_from_one_process_start_one_runner() {
        let home = tempfile::tempdir().expect("a home");
        let workspace = workspace(home.path());
        let spawner = Recorder::default();

        for kind in [RequestKind::Sync, RequestKind::Publish] {
            submit_with(&workspace, kind, &RequestArgs::default(), &spawner).expect("submitted");
        }

        assert_eq!(spawner.0.lock().expect("the recorder").len(), 1);
        let rows = Board::open(&state_dir(&workspace))
            .expect("the ledger")
            .open_requests(0)
            .expect("the requests");
        assert_eq!(rows.len(), 2, "both requests are recorded");
    }

    #[test]
    fn a_runner_is_due_unless_one_serves_or_this_process_just_started_one() {
        let second = Duration::from_secs(1);
        for (served, started_ago, due) in [
            (false, None, true),
            (true, None, false),
            (false, Some(second), false),
            (true, Some(second), false),
            (false, Some(START_WINDOW), true),
            (false, Some(START_WINDOW * 10), true),
        ] {
            assert_eq!(
                spawn_due(served, started_ago),
                due,
                "served={served} started_ago={started_ago:?}"
            );
        }
    }

    #[test]
    fn a_runner_this_process_started_is_starting_while_its_process_lives() {
        let home = tempfile::tempdir().expect("a home");
        let workspace = workspace(home.path());
        let state = state_dir(&workspace);
        assert!(!runner_starting(&state, &|_| true), "none started yet");

        submit_with(
            &workspace,
            RequestKind::Sync,
            &RequestArgs::default(),
            &Recorder::default(),
        )
        .expect("submitted");

        assert!(runner_starting(&state, &|pid| pid == 4242));
        assert!(!runner_starting(&state, &|_| false), "its process is gone");
        assert!(!runner_starting(&home.path().join("other"), &|_| true));
    }

    #[test]
    fn waiting_for_a_stopped_runner_ends_with_its_process_or_fails_at_the_deadline() {
        let polls = std::cell::Cell::new(0);
        let alive = |pid: u32| {
            assert_eq!(pid, 4242);
            polls.set(polls.get() + 1);
            polls.get() < 3
        };
        wait_gone(4242, Instant::now() + Duration::from_secs(30), &alive)
            .expect("the process ended");
        assert_eq!(polls.get(), 3, "polled until the process was gone");

        let error = wait_gone(4242, Instant::now(), &|_| true).expect_err("still alive");
        assert!(error.to_string().contains("4242"), "{error}");
    }

    #[test]
    fn status_starts_nothing_and_creates_nothing() {
        let home = tempfile::tempdir().expect("a home");
        let workspace = workspace(home.path());

        let status = status(&workspace).expect("a status");

        assert!(!status.prepared);
        assert!(status.runner.is_none());
        assert!(!state_dir(&workspace).exists());
    }

    #[test]
    fn ask_stop_enqueues_one_stop_naming_the_runner_and_waits_for_nothing() {
        let home = tempfile::tempdir().expect("a home");
        let workspace = workspace(home.path());
        assert!(!ask_stop(&workspace).expect("no runner"), "nothing to ask");
        assert!(!state_dir(&workspace).exists(), "asking created nothing");

        let lock = try_lock(&state_dir(&workspace), "test")
            .expect("the lock")
            .expect("free");

        assert!(ask_stop(&workspace).expect("asked"));
        let rows = Board::open(&state_dir(&workspace))
            .expect("the ledger")
            .open_requests(0)
            .expect("the requests");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, "stop");
        let args: RequestArgs = serde_json::from_str(&rows[0].args).expect("the arguments");
        assert_eq!(args.runner, Some(lock.info().started_ms));
        assert!(
            owner(&state_dir(&workspace)).expect("the owner").is_some(),
            "the runner still holds the lock: nothing waited for it to go"
        );
    }
}
