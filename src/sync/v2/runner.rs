//! The hidden `brain sync __runner` command.
//!
//! Plan unit M5.1, design 4.7: the process that serves one workspace's v2
//! sync until it is idle, stopped or signalled.
//!
//! It takes the election lock or exits silently, starts the rclone daemon,
//! chooses its migration mode and runs Brain's part of a genesis or a join
//! (M6.2, M6.3), opens the engine with Brain's table adapters and
//! applied-path hooks, regenerates the project task lists from the task
//! tables (M6.7b), watches the root when `sync.watch` is on, and runs the
//! engine's runner loop, rewriting the migration report while a genesis or
//! a join runs. It writes to Brain's log and never to stdout.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use brain_sync::client::{self, RequestArgs, RequestKind};
use brain_sync::remote::daemon::{RcloneDaemon, find_rclone};
use brain_sync::runner::{self as engine_runner, RunOptions, RunnerLock, owner, try_lock};
use brain_sync::{Engine, EngineConfig, RelPath, SkipRules, SystemClock};

use super::migrate::{self, report::Reporter};
use super::{Protocol, config, remote};
use crate::logging::log;
use crate::sync::config::SyncConfig;
use crate::workspace::WorkspaceContext;

/// How long a new runner waits for one that marked itself exiting.
const EXIT_WAIT: Duration = Duration::from_secs(5);
/// How often it looks at the lock meanwhile.
const LOCK_POLL: Duration = Duration::from_millis(20);
/// How many times it tries to open the engine: a daemon left by a runner
/// killed while starting can hold the socket for a moment.
const OPEN_TRIES: u32 = 3;
const OPEN_PAUSE: Duration = Duration::from_secs(1);

/// Serves `workspace`'s runner, or returns at once when the workspace is
/// not on protocol 2, its sync is switched off, or another process already
/// serves it.
///
/// # Errors
///
/// When the engine cannot be configured or opened, or the runner loop ends
/// with an error.
pub fn run(workspace: &WorkspaceContext, sync: &SyncConfig) -> Result<()> {
    let name = workspace.name().as_str();
    if !super::engine_active(sync) {
        let why = if Protocol::of(sync) == Protocol::V2 {
            "has sync switched off"
        } else {
            "is not on protocol 2"
        };
        log(format!("sync runner: {name} {why}; nothing to serve"));
        return Ok(());
    }
    let state_dir = super::client::state_dir(workspace);
    let Some(lock) = acquire(&state_dir)? else {
        log(format!("sync runner: another runner serves {name}"));
        return Ok(());
    };
    log(format!(
        "sync runner: serving {name} pid={}",
        std::process::id()
    ));
    let result = serve(workspace, sync, lock);
    match &result {
        Ok(()) => {}
        Err(error) => log(format!("sync runner: {name} failed: {error:#}")),
    }
    result
}

fn serve(workspace: &WorkspaceContext, sync: &SyncConfig, lock: RunnerLock) -> Result<()> {
    let config = config::engine_config(workspace, sync)?;
    let rules = SkipRules::new(&config);
    // Owned by the engine once installed, so it stops when the runner loop
    // drops the engine, before the lock is released. Dropping it waits for a
    // skill render already running, never for a transfer.
    let hooks = super::hooks::Hooks::spawn(
        lock.state_dir(),
        super::hooks::SkillsReconciler(workspace.clone()),
    )?;
    let (mut engine, report) = open_engine(sync, &config, workspace)?;
    // After the engine's crash recovery, so a journaled document write is
    // finished before a list in it changes.
    super::table::regenerate_project_lists(workspace);
    let _report = report.then(|| Reporter::spawn(lock.state_dir()));
    hooks.install(&mut engine);
    let (hints_tx, hints) = mpsc::channel();
    let _watch = if sync.watch {
        start_watch(workspace.root(), rules, lock.state_dir(), hints_tx)
    } else {
        None
    };
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::flag::register(signal, Arc::clone(&stop))
            .context("installing the runner's signal handlers")?;
    }
    let options = RunOptions::new(sync.debounce(), stop);
    let reason = engine_runner::run(engine, lock, hints, &options)?;
    log(format!(
        "sync runner: {} exited ({reason:?})",
        workspace.name().as_str()
    ));
    Ok(())
}

/// Takes the election lock. When a runner holds it and has marked itself
/// exiting, waits up to 5 s for it to leave; when a live runner holds it,
/// returns `None`.
fn acquire(state_dir: &Path) -> Result<Option<RunnerLock>> {
    let deadline = Instant::now() + EXIT_WAIT;
    loop {
        if let Some(lock) = try_lock(state_dir, env!("CARGO_PKG_VERSION"))? {
            return Ok(Some(lock));
        }
        let leaving = owner(state_dir)?.is_none() || client::runner_exiting(state_dir)?;
        if !leaving || Instant::now() >= deadline {
            return Ok(None);
        }
        thread::sleep(LOCK_POLL);
    }
}

/// Starts the daemon, prepares the runner's migration mode and opens the
/// engine, with legacy reuse for a genesis. True with the engine while a
/// genesis or a join is under way or may start.
fn open_engine(
    sync: &SyncConfig,
    config: &EngineConfig,
    workspace: &WorkspaceContext,
) -> Result<(Engine, bool)> {
    let rclone = find_rclone().context("rclone is not on PATH")?;
    let name = workspace.name().as_str();
    let mut tries = 0;
    loop {
        tries += 1;
        let opened =
            RcloneDaemon::start(remote::daemon_spec(sync, &config.state_dir, rclone.clone()))
                .context("starting the rclone daemon")
                .and_then(|daemon| {
                    let prepared = migrate::prepare(
                        &daemon,
                        workspace.root(),
                        &config.state_dir,
                        &workspace.paths().sync_csv_baselines(),
                        workspace.id(),
                        name,
                    )?;
                    let config = EngineConfig {
                        legacy_reuse: prepared.legacy_reuse,
                        join_base: prepared.join_base,
                        ..config.clone()
                    };
                    let engine = Engine::open(
                        config,
                        Box::new(daemon),
                        super::table::adapters(workspace),
                        Box::new(SystemClock),
                    )?;
                    Ok((engine, prepared.report))
                });
        match opened {
            Ok(engine) => return Ok(engine),
            Err(error) if tries < OPEN_TRIES => {
                log(format!(
                    "sync runner: opening the engine failed, trying again: {error:#}"
                ));
                thread::sleep(OPEN_PAUSE);
            }
            Err(error) => return Err(error),
        }
    }
}

/// Starts the watcher, or logs why it could not: the hourly and start-up
/// reconcile still find every change.
fn start_watch(
    root: &Path,
    rules: SkipRules,
    state_dir: &Path,
    hints: Sender<Vec<RelPath>>,
) -> Option<super::watch::WatchHandle> {
    let skip_root = root.to_path_buf();
    let overflow_state = state_dir.to_path_buf();
    super::watch::spawn(
        root,
        move |path| watch_skips(&rules, &skip_root, path),
        hints,
        move || request_reconcile(&overflow_state),
    )
    .inspect_err(|error| log(format!("sync runner: the watcher did not start: {error:#}")))
    .ok()
}

/// Whether the watcher drops a hint for `path`: what capture skips, with a
/// path that is not a regular file (a directory, or a path already gone)
/// matched as a directory, so a skipped directory's own path is dropped too.
fn watch_skips(rules: &SkipRules, root: &Path, path: &RelPath) -> bool {
    let is_directory =
        std::fs::symlink_metadata(path.under(root)).map_or(true, |metadata| !metadata.is_file());
    rules.skips(path, is_directory)
}

/// A watcher overflow: events were lost, so the runner reconciles.
fn request_reconcile(state_dir: &Path) {
    log("sync runner: the watcher lost events; requesting a reconcile");
    if let Err(error) = client::enqueue(state_dir, RequestKind::Reconcile, &RequestArgs::default())
    {
        log(format!(
            "sync runner: the reconcile request failed: {error:#}"
        ));
    }
}

#[cfg(test)]
mod tests;
