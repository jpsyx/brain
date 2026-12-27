//! What the guard process does.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use fs2::FileExt;
use nix::sys::signal::{SigSet, Signal, kill};
use nix::unistd::{Pid, getpgrp, getpid};

use super::files::{open, verify_directory};
use crate::ownership::process::members;

/// The stages of a normal quit, with the same waits.
const STAGES: [(Signal, Duration); 3] = [
    (Signal::SIGHUP, Duration::from_millis(400)),
    (Signal::SIGTERM, Duration::from_millis(600)),
    (Signal::SIGKILL, Duration::from_secs(1)),
];
const STOP_POLL: Duration = Duration::from_millis(100);
/// Slower, because this one lists every process.
const GROUP_POLL: Duration = Duration::from_secs(1);
/// The exit code of a command that could not run its own command.
const NOT_STARTED: i32 = 125;

/// What the terminal or a stop sends to the whole group. The guard has to
/// outlive the agent, so only SIGKILL ends it early.
const FOR_THE_AGENT: [Signal; 7] = [
    Signal::SIGHUP,
    Signal::SIGINT,
    Signal::SIGQUIT,
    Signal::SIGTERM,
    Signal::SIGTSTP,
    Signal::SIGTTIN,
    Signal::SIGTTOU,
];

/// Run as a guard if the arguments say so, and return the exit code. Call it
/// before anything else, because these arguments are not for the command line
/// parser.
#[must_use]
pub fn run_if_asked(arguments: impl Iterator<Item = OsString>) -> Option<i32> {
    let mut arguments = arguments.skip(1);
    if arguments.next()? != super::COMMAND {
        return None;
    }
    Some(
        guard(&arguments.collect::<Vec<_>>()).unwrap_or_else(|error| {
            // A dead TUI may have already closed the PTY master (EIO) or stderr
            // pipe (EPIPE); keep refusal output best-effort so exit 125 never
            // turns into a panic (101).
            let _ = writeln!(io::stderr(), "brain: this agent was not started: {error}");
            NOT_STARTED
        }),
    )
}

fn guard(arguments: &[OsString]) -> io::Result<i32> {
    let [lock, live, program, rest @ ..] = arguments else {
        return Err(io::Error::other("wrong arguments"));
    };
    let me = getpid();
    if getpgrp() != me {
        return Err(io::Error::other("its guard does not lead a process group"));
    }
    let held = open(lock.as_ref())?;
    lock_exclusive_retrying(&held)?;
    let (live, watched) = (open(live.as_ref())?, open(live.as_ref())?);
    let (live_meta, watched_meta) = (live.metadata()?, watched.metadata()?);
    if (live_meta.dev(), live_meta.ino()) != (watched_meta.dev(), watched_meta.ino()) {
        return Err(io::Error::other("its TUI lock changed during startup"));
    }
    if !is_held(&live) {
        return Err(io::Error::other("its TUI has ended"));
    }
    // A child inherits what is blocked, so it starts first.
    let mut agent = Command::new(program).args(rest).spawn()?;
    FOR_THE_AGENT
        .into_iter()
        .collect::<SigSet>()
        .thread_block()?;
    let tui_ended = Arc::new(AtomicBool::new(false));
    let watcher_ended = Arc::clone(&tui_ended);
    let stop = PathBuf::from(lock).with_extension("stop");
    std::thread::spawn(move || after_the_tui(watched, &stop, &watcher_ended));
    let status = agent.wait()?;
    // A live TUI handles what the agent left behind, as part of its own stop.
    // Once TUI death is observed, latch it and stop polling the dead lock file
    // so reaping or re-locking that file can never make the TUI look live again
    // or contend with live-lock scans.
    if tui_ended.load(Ordering::Acquire) || is_unlinked(&live) || !is_held(&live) {
        drop(live);
        while !is_alone(me) {
            std::thread::sleep(GROUP_POLL);
        }
    }
    drop(held);
    Ok(exit_code(status))
}

fn lock_exclusive_retrying(file: &File) -> io::Result<()> {
    loop {
        match FileExt::lock_exclusive(file) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

fn lock_shared_retrying(file: &File) -> io::Result<()> {
    loop {
        match FileExt::lock_shared(file) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// Wait for the TUI to end, hang up like its terminal does, then stop the group
/// when asked.
fn after_the_tui(live: File, stop: &Path, tui_ended: &AtomicBool) {
    if lock_shared_retrying(&live).is_err() {
        return;
    }
    tui_ended.store(true, Ordering::Release);
    let _ = FileExt::unlock(&live);
    drop(live);
    // The kernel hangs up the session leader only, and that is this process.
    signal_own_group(Signal::SIGHUP);
    while !stop_requested(stop) {
        std::thread::sleep(STOP_POLL);
    }
    for (signal, wait) in STAGES {
        signal_own_group(signal);
        std::thread::sleep(wait);
    }
}

fn stop_requested(stop: &Path) -> bool {
    let parent_safe = stop
        .parent()
        .is_some_and(|dir| verify_directory(dir).is_ok());
    parent_safe
        && fs::symlink_metadata(stop).is_ok_and(|meta| {
            meta.is_file() && meta.uid() == nix::unistd::geteuid().as_raw() && meta.nlink() == 1
        })
}

/// Process 0 means the caller's own group: no ID that could be somebody else's.
fn signal_own_group(signal: Signal) {
    let _ = kill(Pid::from_raw(0), signal);
}

/// Unlocks at once: a lock that stays would make the TUI look alive.
fn is_held(live: &File) -> bool {
    FileExt::try_lock_shared(live)
        .and_then(|()| FileExt::unlock(live))
        .is_err()
}

fn is_unlinked(file: &File) -> bool {
    file.metadata().is_ok_and(|meta| meta.nlink() == 0)
}

/// An unreadable list means no.
fn is_alone(me: Pid) -> bool {
    u32::try_from(me.as_raw())
        .ok()
        .and_then(members)
        .is_some_and(|left| {
            left.iter()
                .all(|(pid, _)| i32::try_from(*pid) == Ok(me.as_raw()))
        })
}

fn exit_code(status: ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or_default())
}
