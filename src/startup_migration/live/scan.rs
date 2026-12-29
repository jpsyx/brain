//! Scanning kernel-locked live records, legacy fallbacks, and idle server shutdown.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, ensure};
use fs2::FileExt as _;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

use super::{LiveInstance, LiveKind, LiveRecord, RECORD_SCHEMA_VERSION, live_dir};

const MAX_RECORD_BYTES: usize = 4096;

/// Scans kernel-flocked live records under `~/.cache/brain/live/`.
///
/// Reaps unlocked crash remnants and appends conservative legacy `tui.lock`
/// and `server/process.json` fallback records for older running Brain processes
/// that do not write `~/.cache/brain/live/` lock files.
pub fn scan_live_instances(home: &Path) -> Result<Vec<LiveInstance>> {
    let home_uid = fs::metadata(home)?.uid();
    let mut instances = scan_locked_records(&live_dir(home), home_uid)?;
    let seen_pids: HashSet<(LiveKind, u32)> = instances
        .iter()
        .filter(|instance| instance.pid > 0)
        .map(|instance| (instance.kind, instance.pid))
        .collect();
    append_legacy_tui_locks(home, home_uid, &seen_pids, &mut instances);
    append_legacy_server_record(home, home_uid, &seen_pids, &mut instances);
    Ok(instances)
}

fn scan_locked_records(live_directory: &Path, home_uid: u32) -> Result<Vec<LiveInstance>> {
    let metadata = match fs::symlink_metadata(live_directory) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    ensure!(
        metadata.is_dir() && metadata.uid() == home_uid,
        "unsafe Brain live directory"
    );
    let mut entries = Vec::new();
    for entry in fs::read_dir(live_directory)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "lock") {
            entries.push(path);
        }
    }
    entries.sort();
    Ok(entries
        .iter()
        .filter_map(|path| inspect_live_lock_file(path, home_uid))
        .collect())
}

fn inspect_live_lock_file(path: &Path, home_uid: u32) -> Option<LiveInstance> {
    let entry_metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return None,
        Err(_) => return Some(unknown_locked_instance(path)),
    };
    if !entry_metadata.is_file() || entry_metadata.uid() != home_uid {
        return None;
    }
    // This is a probe. Removing write access does not release a live flock.
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return None,
        Err(_) => return Some(unknown_locked_instance(path)),
    };
    match file.try_lock_exclusive() {
        Ok(()) => {
            let _ = fs::remove_file(path);
            None
        }
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            Some(parse_locked_record(path, &file))
        }
        Err(_) => Some(unknown_locked_instance(path)),
    }
}

fn parse_locked_record(path: &Path, file: &File) -> LiveInstance {
    let mut bytes = Vec::new();
    if file
        .take(MAX_RECORD_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_RECORD_BYTES
    {
        return unknown_locked_instance(path);
    }
    match serde_json::from_slice::<LiveRecord>(&bytes) {
        Ok(record) if record.schema_version == RECORD_SCHEMA_VERSION && record.pid > 0 => {
            LiveInstance {
                kind: record.kind,
                pid: record.pid,
                version: Some(record.version),
                compat_epoch: record.compat_epoch,
                workspace_id: record.workspace_id,
                workspace_name: record.workspace_name,
            }
        }
        _ => unknown_locked_instance(path),
    }
}

fn unknown_locked_instance(path: &Path) -> LiveInstance {
    let is_server = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("server-"));
    LiveInstance {
        kind: if is_server {
            LiveKind::Server
        } else {
            LiveKind::Tui
        },
        pid: 0,
        version: None,
        compat_epoch: 0,
        workspace_id: None,
        workspace_name: None,
    }
}

fn append_legacy_tui_locks(
    home: &Path,
    home_uid: u32,
    seen: &HashSet<(LiveKind, u32)>,
    instances: &mut Vec<LiveInstance>,
) {
    let Ok(entries) = fs::read_dir(home.join(".cache/brain/workspaces")) else {
        return;
    };
    let mut locks: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("tui.lock"))
        .collect();
    locks.sort();
    instances.extend(
        locks
            .iter()
            .filter_map(|lock_path| read_legacy_tui_lock(lock_path, home_uid, seen)),
    );
}

fn read_legacy_tui_lock(
    lock_path: &Path,
    home_uid: u32,
    seen: &HashSet<(LiveKind, u32)>,
) -> Option<LiveInstance> {
    let metadata = fs::symlink_metadata(lock_path).ok()?;
    if !metadata.is_file() || metadata.uid() != home_uid {
        return None;
    }
    let text = fs::read_to_string(lock_path).ok()?;
    let pid = text.trim().parse::<u32>().ok()?;
    if pid == 0 || seen.contains(&(LiveKind::Tui, pid)) || !crate::server::lifecycle::pid_alive(pid)
    {
        return None;
    }
    Some(LiveInstance {
        kind: LiveKind::Tui,
        pid,
        version: None,
        compat_epoch: 0,
        workspace_id: None,
        workspace_name: None,
    })
}

fn append_legacy_server_record(
    home: &Path,
    home_uid: u32,
    seen: &HashSet<(LiveKind, u32)>,
    instances: &mut Vec<LiveInstance>,
) {
    let server_record = home.join(".cache/brain/server/process.json");
    if let Ok(metadata) = fs::symlink_metadata(&server_record)
        && metadata.is_file()
        && metadata.uid() == home_uid
        && let Ok(bytes) = fs::read(&server_record)
        && let Ok(record) =
            serde_json::from_slice::<crate::server::lifecycle::ProcessRecord>(&bytes)
        && record.pid > 0
        && !seen.contains(&(LiveKind::Server, record.pid))
        && crate::server::lifecycle::pid_alive(record.pid)
    {
        instances.push(LiveInstance {
            kind: LiveKind::Server,
            pid: record.pid,
            version: None,
            compat_epoch: 0,
            workspace_id: None,
            workspace_name: None,
        });
    }
}

/// Stops an idle background-only shared server (`live_leases == 0`, for example
/// one started by `brain habits`). Leaves any server with active TUI leases untouched.
pub fn stop_idle_background_server(home: &Path, timeout: Duration) -> Result<bool> {
    let paths =
        crate::server::lifecycle::ServerPaths::from_directory(home.join(".cache/brain/server"));
    let client = crate::server::control::ServerClient::new(paths);
    let Ok((record, snapshot)) = client.snapshot() else {
        return Ok(false);
    };
    if snapshot.live_leases > 0 || snapshot.background_leases > 0 {
        return Ok(false);
    }
    eprintln!(
        "{}",
        crate::theme::Theme::active().info("Stopping idle background Brain server…")
    );
    crate::logging::log(format!(
        "startup migration: stopping idle background server pid={}",
        record.pid
    ));
    let raw_pid = i32::try_from(record.pid).context("server pid out of range")?;
    match kill(Pid::from_raw(raw_pid), Signal::SIGTERM) {
        Ok(()) | Err(nix::errno::Errno::ESRCH) => {}
        Err(error) => {
            return Err(error).with_context(|| {
                format!("sending SIGTERM to idle background server {}", record.pid)
            });
        }
    }
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !crate::server::lifecycle::pid_alive(record.pid) {
            let _ = scan_live_instances(home);
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(!crate::server::lifecycle::pid_alive(record.pid))
}
