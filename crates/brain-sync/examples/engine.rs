//! Runs one engine on a local-directory remote through the rclone daemon
//! (plan unit M2.7), for the kill test and the performance harness.
//!
//! ```text
//! engine <root> <state_dir> <staging_dir> <remote_dir> [--once]
//! ```
//!
//! `<remote_dir>` may instead be an rclone connection string such as
//! `:local,no_clone=true:/abs/dir`, which the scale harness (M2.8) uses so
//! a local copy really moves bytes.
//!
//! ```text
//! engine <root> <state_dir> <staging_dir> <remote_dir> --runner
//! ```
//!
//! With `--runner` (plan unit M4.2) it takes the election lock, or exits at
//! once when another process holds it, then opens the engine and serves
//! durable requests through `runner::run` until a `Stop` request, or 60 s
//! idle with no frontend. It has no watcher: changes reach it through
//! requests and the periodic reconcile. Opening the engine is tried up to
//! five times, a second apart.
//!
//! Otherwise it loops `step` with all work and prints one line per step
//! that did something. With `--once` it exits when settled. Without it, it keeps
//! going: once settled it waits, 100 ms doubling to 1 s, then reconciles
//! and discovers again. A step that fails is reported and retried after the
//! same backoff. `--once` gives up after two minutes without settling.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use brain_sync::config::{DEFAULT_LARGE_THRESHOLD, DEFAULT_MAX_DELETE_PERCENT};
use brain_sync::remote::daemon::{DaemonSpec, RcloneDaemon, find_rclone};
use brain_sync::runner::{self, RunOptions, try_lock};
use brain_sync::{Capture, Engine, EngineConfig, StepReport, SystemClock, Work, WorkspaceId};

/// Every workspace this example syncs is the same one.
const WORKSPACE: u128 = 0x4444_4444_4444_4444_8444_0000_0000_0e0e;
/// The pause between steps while work is in flight.
const BUSY: Duration = Duration::from_millis(10);
/// The first and the longest pause once settled or after a failed step.
const IDLE_FIRST: Duration = Duration::from_millis(100);
const IDLE_MAX: Duration = Duration::from_secs(1);
/// How long `--once` may take.
const ONCE_LIMIT: Duration = Duration::from_secs(120);
/// How many times `--runner` tries to open the engine.
const OPEN_TRIES: u32 = 5;
/// The runner's debounce in `--runner` mode.
const DEBOUNCE: Duration = Duration::from_secs(1);

struct Args {
    root: PathBuf,
    state_dir: PathBuf,
    staging_dir: PathBuf,
    remote_dir: PathBuf,
    once: bool,
    runner: bool,
}

fn parse() -> anyhow::Result<Args> {
    let mut once = false;
    let mut runner = false;
    let mut positional = Vec::new();
    for arg in std::env::args_os().skip(1) {
        if arg == "--once" {
            once = true;
        } else if arg == "--runner" {
            runner = true;
        } else {
            positional.push(PathBuf::from(arg));
        }
    }
    let [root, state_dir, staging_dir, remote_dir] =
        <[PathBuf; 4]>::try_from(positional).map_err(|_| {
            anyhow::anyhow!(
                "usage: engine <root> <state_dir> <staging_dir> <remote_dir> [--once | --runner]"
            )
        })?;
    Ok(Args {
        root,
        state_dir,
        staging_dir,
        remote_dir,
        once,
        runner,
    })
}

/// The daemon's `fs`: an rclone connection string (`:local,...:<dir>`) as
/// given, or a directory, created and made absolute.
fn remote_fs(remote: &Path) -> anyhow::Result<String> {
    let text = remote.to_str().context("the remote is not UTF-8")?;
    if text.starts_with(':') {
        return Ok(text.to_owned());
    }
    fs::create_dir_all(remote).with_context(|| format!("creating {}", remote.display()))?;
    let absolute = std::path::absolute(remote)?;
    Ok(absolute
        .to_str()
        .context("the remote directory is not UTF-8")?
        .to_owned())
}

fn open(args: &Args) -> anyhow::Result<Engine> {
    let rclone = find_rclone().context("rclone is not on PATH")?;
    let daemon = RcloneDaemon::start(DaemonSpec {
        rclone,
        env: Vec::new(),
        fs: remote_fs(&args.remote_dir)?,
        legacy_fs: None,
        state_dir: args.state_dir.clone(),
        log: brain_sync::log::noop_sink(),
    })?;
    let config = EngineConfig {
        workspace: WorkspaceId(uuid::Uuid::from_u128(WORKSPACE)),
        root: args.root.clone(),
        state_dir: args.state_dir.clone(),
        staging_dir: args.staging_dir.clone(),
        // One machine per state directory, stable across restarts.
        hardware: format!("example:{}", args.state_dir.display()),
        actor: "member".to_owned(),
        excludes: Vec::new(),
        max_size: None,
        max_delete_percent: DEFAULT_MAX_DELETE_PERCENT,
        large_threshold: DEFAULT_LARGE_THRESHOLD,
        legacy_reuse: false,
        join_base: None,
        log: brain_sync::log::noop_sink(),
    };
    Engine::open(config, Box::new(daemon), Vec::new(), Box::new(SystemClock))
}

/// One line for a step that did something, or `None`.
fn line(report: &StepReport) -> Option<String> {
    let busy = report.captured
        + report.published
        + report.discovered
        + report.applied.len()
        + report.deferred;
    (busy > 0).then(|| {
        format!(
            "captured {} hashed {} published {} discovered {} applied {} deferred {} in flight {}",
            report.captured,
            report.hashed,
            report.published,
            report.discovered,
            report.applied.len(),
            report.deferred,
            report.in_flight
        )
    })
}

fn run(args: &Args) -> anyhow::Result<()> {
    let mut engine = open(args)?;
    let started = Instant::now();
    let follow_up = Work {
        capture: Capture::Hints,
        discover: false,
        ..Work::all()
    };
    let mut work = Work::all();
    let mut idle = IDLE_FIRST;
    loop {
        if args.once && started.elapsed() > ONCE_LIMIT {
            bail!("the engine did not settle within {ONCE_LIMIT:?}");
        }
        let pause = match engine.step(&work) {
            Ok(report) => {
                if let Some(line) = line(&report) {
                    println!("{line}");
                }
                if report.settled && args.once {
                    return Ok(());
                }
                if report.settled {
                    work = Work::all();
                    let pause = idle;
                    idle = (idle * 2).min(IDLE_MAX);
                    pause
                } else {
                    work = follow_up;
                    idle = IDLE_FIRST;
                    BUSY
                }
            }
            Err(error) => {
                eprintln!("step failed: {error:#}");
                work = Work::all();
                let pause = idle;
                idle = (idle * 2).min(IDLE_MAX);
                pause
            }
        };
        thread::sleep(pause);
    }
}

/// Opens the engine, trying again a few times: a runner killed while its
/// rclone daemon started leaves a daemon that holds the socket before it
/// answers, and the next start fails until it does (an M2 known issue).
fn open_retrying(args: &Args) -> anyhow::Result<Engine> {
    let mut tries = 0;
    loop {
        tries += 1;
        match open(args) {
            Ok(engine) => return Ok(engine),
            Err(error) if tries < OPEN_TRIES => {
                eprintln!("engine: opening failed, trying again: {error:#}");
                thread::sleep(IDLE_MAX);
            }
            Err(error) => return Err(error),
        }
    }
}

/// `--runner`: one runner for the state directory, or none when another
/// process is it.
fn serve(args: &Args) -> anyhow::Result<()> {
    let Some(lock) = try_lock(&args.state_dir, env!("CARGO_PKG_VERSION"))? else {
        println!("another runner holds the lock");
        return Ok(());
    };
    let engine = open_retrying(args)?;
    // The sender lives as long as the runner: no watcher sends hints.
    let (_hints, receiver) = mpsc::channel();
    let options = RunOptions::new(DEBOUNCE, Arc::new(AtomicBool::new(false)));
    let reason = runner::run(engine, lock, receiver, &options)?;
    println!("runner exited: {reason:?}");
    Ok(())
}

fn main() -> ExitCode {
    let result = parse().and_then(|args| {
        if args.runner {
            serve(&args)
        } else {
            run(&args)
        }
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("engine: {error:#}");
            ExitCode::FAILURE
        }
    }
}
