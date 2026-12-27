//! Process facts from the operating system. Slow: keep it off the UI thread.
//!
//! Nothing here sends a signal. Between looking at a process and signaling it
//! the ID could change hands, so only an agent's own guard may signal it.

use std::io::Read as _;
use std::os::unix::process::CommandExt as _;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use nix::errno::Errno;
use nix::sys::signal::{kill, killpg};
use nix::unistd::Pid;

use super::decision::{GroupEvidence, Observed};

const PS_LIMIT: Duration = Duration::from_secs(2);

/// The process facts ownership needs. Tests supply their own.
pub trait ProcessProbe: Send + Sync {
    /// The start time of `pid`, in the system's own resolution: whole seconds
    /// on macOS, hundredths on Linux.
    fn started(&self, pid: u32) -> Observed;
    /// The process group whose ID is `pid`.
    fn group(&self, pid: u32) -> GroupEvidence;
    /// Process IDs and command names left in that group, for a message.
    /// `None` when they could not be read.
    fn members(&self, pid: u32) -> Option<Vec<(u32, String)>>;
}

/// The real probe.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemProbe;

/// `None` for an ID that no agent can have.
fn agent_id(pid: u32) -> Option<Pid> {
    let raw = i32::try_from(pid).ok().filter(|raw| *raw > 1)?;
    (raw != nix::unistd::getpgrp().as_raw()).then(|| Pid::from_raw(raw))
}

/// Exit success and output. Bounded, because on macOS a process another thread
/// starts at the same moment can inherit this pipe and hold it open. In its own
/// group, so that a guard does not count it.
fn ps(arguments: &[&str]) -> Option<(bool, String)> {
    let mut child = Command::new("/bin/ps")
        .args(arguments)
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut output = child.stdout.take()?;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let read = output.read_to_string(&mut text).map(|_| text);
        let _ = sender.send(read);
    });
    let text = receiver.recv_timeout(PS_LIMIT);
    if text.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().ok()?;
    Some((status.success(), text.ok()?.ok()?.trim().to_owned()))
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn parse_ps_start_time(output: Option<(bool, String)>) -> Option<String> {
    let (true, text) = output? else {
        return None;
    };
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(target_os = "macos")]
fn start_time(pid: u32) -> Option<String> {
    parse_ps_start_time(ps(&["-o", "lstart=", "-p", &pid.to_string()]))
}

#[cfg(not(target_os = "macos"))]
fn start_time(pid: u32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Field 22, counted after the command name, which may hold spaces.
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(19).map(str::to_owned)
}

/// The processes of group `pid` that have not ended. `None` when unreadable.
pub(super) fn members(pid: u32) -> Option<Vec<(u32, String)>> {
    let (true, listing) = ps(&["-axo", "pid=,pgid=,stat=,comm="])? else {
        return None;
    };
    let member = |line: &str| {
        let mut fields = line.split_whitespace();
        let member = fields.next()?.parse().ok()?;
        let group: u32 = fields.next()?.parse().ok()?;
        let ended = fields.next()?.starts_with('Z');
        let command = fields.collect::<Vec<_>>().join(" ");
        let name = command.rsplit('/').next().unwrap_or_default().to_owned();
        (group == pid && !ended).then_some((member, name))
    };
    Some(listing.lines().filter_map(member).collect())
}

impl ProcessProbe for SystemProbe {
    fn started(&self, pid: u32) -> Observed {
        // Only the kernel's own "no such process" counts as missing.
        if agent_id(pid).is_some_and(|id| kill(id, None) == Err(Errno::ESRCH)) {
            return Observed::Missing;
        }
        start_time(pid).map_or(Observed::Unreadable, Observed::Started)
    }

    fn group(&self, pid: u32) -> GroupEvidence {
        let Some(group) = agent_id(pid) else {
            return GroupEvidence::Unreadable;
        };
        match killpg(group, None) {
            Ok(()) => GroupEvidence::Present {
                leader: self.started(pid),
            },
            Err(Errno::ESRCH) => GroupEvidence::Empty,
            // macOS answers EPERM while only an unreaped leader is left.
            Err(_) => GroupEvidence::Unreadable,
        }
    }

    fn members(&self, pid: u32) -> Option<Vec<(u32, String)>> {
        members(pid)
    }
}

/// This boot's ID. Its error stops a launch: without it no reboot can be proven.
pub fn boot_id() -> std::io::Result<String> {
    #[cfg(target_os = "macos")]
    let raw = {
        let output = Command::new("/usr/sbin/sysctl")
            .args(["-n", "kern.bootsessionuuid"])
            .stdin(Stdio::null())
            .output()?;
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    #[cfg(not(target_os = "macos"))]
    let raw = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    uuid::Uuid::parse_str(raw.trim())
        .map(|id| id.to_string())
        .map_err(|_| std::io::Error::other("this computer's boot ID could not be read"))
}
