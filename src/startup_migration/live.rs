//! Kernel-locked live process records for long-running Brain TUIs and servers.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, ensure};
use fs2::FileExt as _;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::compat::{CompatSubject, RUNTIME_COMPAT_EPOCH};
use crate::workspace::WorkspaceId;

const RECORD_SCHEMA_VERSION: u32 = 1;
const MAX_RECORD_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LiveKind {
    Tui,
    Server,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveRecord {
    pub schema_version: u32,
    pub kind: LiveKind,
    pub pid: u32,
    pub version: String,
    pub compat_epoch: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<WorkspaceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveInstance {
    pub kind: LiveKind,
    pub pid: u32,
    pub version: Option<String>,
    pub compat_epoch: u32,
    pub workspace_id: Option<WorkspaceId>,
    pub workspace_name: Option<String>,
}

impl LiveInstance {
    #[must_use]
    pub fn label(&self) -> String {
        match (self.kind, self.workspace_name.as_deref()) {
            (LiveKind::Tui, Some(name)) => format!("TUI {name} (pid {})", self.pid),
            (LiveKind::Tui, None) => format!("TUI (pid {})", self.pid),
            (LiveKind::Server, _) => format!("server (pid {})", self.pid),
        }
    }

    #[must_use]
    pub(crate) fn as_compat_subject(&self) -> CompatSubject {
        CompatSubject {
            label: self.label(),
            compat_epoch: self.compat_epoch,
        }
    }
}

/// Process-lifetime OS lock proving this TUI or shared server is alive.
pub struct LiveGuard {
    _file: File,
    path: PathBuf,
}

impl LiveGuard {
    pub fn register_tui(
        home: &Path,
        workspace_id: WorkspaceId,
        workspace_name: &str,
    ) -> Result<Self> {
        Self::register_at(
            home,
            &LiveRecord {
                schema_version: RECORD_SCHEMA_VERSION,
                kind: LiveKind::Tui,
                pid: std::process::id(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
                compat_epoch: RUNTIME_COMPAT_EPOCH,
                workspace_id: Some(workspace_id),
                workspace_name: Some(workspace_name.to_owned()),
            },
        )
    }

    pub fn register_server(home: &Path) -> Result<Self> {
        Self::register_at(
            home,
            &LiveRecord {
                schema_version: RECORD_SCHEMA_VERSION,
                kind: LiveKind::Server,
                pid: std::process::id(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
                compat_epoch: RUNTIME_COMPAT_EPOCH,
                workspace_id: None,
                workspace_name: None,
            },
        )
    }

    pub fn register_at(home: &Path, record: &LiveRecord) -> Result<Self> {
        let dir = prepare_live_dir(home)?;
        let prefix = match record.kind {
            LiveKind::Tui => "tui",
            LiveKind::Server => "server",
        };
        let path = dir.join(format!("{prefix}-{}-{}.lock", record.pid, Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
            .open(&path)
            .with_context(|| format!("creating live record {}", path.display()))?;
        file.try_lock_exclusive()
            .with_context(|| format!("locking live record {}", path.display()))?;
        let bytes = serde_json::to_vec(record).context("serializing live process record")?;
        file.write_all(&bytes)
            .with_context(|| format!("writing live record {}", path.display()))?;
        file.flush()
            .with_context(|| format!("flushing live record {}", path.display()))?;
        Ok(Self { _file: file, path })
    }
}

impl Drop for LiveGuard {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(&self.path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            crate::logging::log(format!(
                "live guard removal failed path={} error={error}",
                self.path.display()
            ));
        }
    }
}

#[must_use]
pub(crate) fn live_dir(home: &Path) -> PathBuf {
    home.join(".cache/brain/live")
}

pub(crate) fn prepare_live_dir(home: &Path) -> Result<PathBuf> {
    let cache = home.join(".cache/brain");
    crate::skills::install_transaction::prepare_cache_directory(&cache)?;
    let dir = live_dir(home);
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
        .with_context(|| format!("securing {}", dir.display()))?;
    let meta = fs::symlink_metadata(&dir)?;
    ensure!(
        meta.is_dir() && meta.uid() == fs::metadata(home)?.uid(),
        "unsafe Brain live directory"
    );
    Ok(dir)
}

/// Scan kernel-flocked live records under `~/.cache/brain/live/`.
///
/// Reaps unlocked crash remnants and appends conservative legacy `tui.lock`
/// and `server/process.json` fallback records for pre-`0.114.0` processes
/// whose PID is not already represented.
pub fn scan_live_instances(home: &Path) -> Result<Vec<LiveInstance>> {
    let mut found = Vec::new();
    let mut seen_pids = HashSet::new();
    let home_uid = fs::metadata(home)?.uid();
    let dir = live_dir(home);
    if let Ok(meta) = fs::symlink_metadata(&dir) {
        ensure!(
            meta.is_dir() && meta.uid() == home_uid,
            "unsafe Brain live directory"
        );
        let mut entries: Vec<PathBuf> = fs::read_dir(&dir)?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "lock"))
            .collect();
        entries.sort();
        for path in entries {
            let Ok(entry_meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !entry_meta.is_file() || entry_meta.uid() != home_uid {
                continue;
            }
            let Ok(file) = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
                .open(&path)
            else {
                continue;
            };
            match file.try_lock_exclusive() {
                Ok(()) => {
                    let _ = fs::remove_file(&path);
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    let instance = parse_locked_record(&path);
                    if instance.pid > 0 {
                        seen_pids.insert((instance.kind, instance.pid));
                    }
                    found.push(instance);
                }
                Err(_) => {
                    found.push(unknown_locked_instance(&path));
                }
            }
        }
    }
    append_legacy_instances(home, home_uid, &seen_pids, &mut found);
    Ok(found)
}

fn parse_locked_record(path: &Path) -> LiveInstance {
    let Ok(bytes) = fs::read(path) else {
        return unknown_locked_instance(path);
    };
    if bytes.len() > MAX_RECORD_BYTES {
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

fn append_legacy_instances(
    home: &Path,
    home_uid: u32,
    seen: &HashSet<(LiveKind, u32)>,
    out: &mut Vec<LiveInstance>,
) {
    let workspaces_dir = home.join(".cache/brain/workspaces");
    if let Ok(entries) = fs::read_dir(&workspaces_dir) {
        let mut locks: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path().join("tui.lock"))
            .collect();
        locks.sort();
        for lock in locks {
            if let Ok(meta) = fs::symlink_metadata(&lock)
                && meta.is_file()
                && meta.uid() == home_uid
                && let Ok(text) = fs::read_to_string(&lock)
                && let Ok(pid) = text.trim().parse::<u32>()
                && pid > 0
                && !seen.contains(&(LiveKind::Tui, pid))
                && crate::server::lifecycle::pid_alive(pid)
            {
                out.push(LiveInstance {
                    kind: LiveKind::Tui,
                    pid,
                    version: None,
                    compat_epoch: 0,
                    workspace_id: None,
                    workspace_name: None,
                });
            }
        }
    }
    let server_record = home.join(".cache/brain/server/process.json");
    if let Ok(meta) = fs::symlink_metadata(&server_record)
        && meta.is_file()
        && meta.uid() == home_uid
        && let Ok(bytes) = fs::read(&server_record)
        && let Ok(record) =
            serde_json::from_slice::<crate::server::lifecycle::ProcessRecord>(&bytes)
        && record.pid > 0
        && !seen.contains(&(LiveKind::Server, record.pid))
        && crate::server::lifecycle::pid_alive(record.pid)
    {
        out.push(LiveInstance {
            kind: LiveKind::Server,
            pid: record.pid,
            version: None,
            compat_epoch: 0,
            workspace_id: None,
            workspace_name: None,
        });
    }
}

/// Stop an idle background-only shared server (`live_leases == 0`, e.g. from
/// `brain habits`). Leaves any server with active TUI leases untouched.
pub fn stop_idle_background_server(home: &Path, timeout: Duration) -> Result<bool> {
    let paths =
        crate::server::lifecycle::ServerPaths::from_directory(home.join(".cache/brain/server"));
    let client = crate::server::control::ServerClient::new(paths);
    let Ok((record, snapshot)) = client.snapshot() else {
        return Ok(false);
    };
    if snapshot.live_leases > 0 {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_guard_reports_active_instance_and_cleans_up_on_drop() {
        let tmp = tempfile::tempdir().unwrap();
        let ws_id = WorkspaceId::new();
        let guard = LiveGuard::register_tui(tmp.path(), ws_id, "brain").unwrap();
        let live = scan_live_instances(tmp.path()).unwrap();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].kind, LiveKind::Tui);
        assert_eq!(live[0].pid, std::process::id());
        assert_eq!(live[0].compat_epoch, RUNTIME_COMPAT_EPOCH);
        assert_eq!(live[0].workspace_id, Some(ws_id));
        assert_eq!(live[0].workspace_name.as_deref(), Some("brain"));

        drop(guard);
        assert!(scan_live_instances(tmp.path()).unwrap().is_empty());
    }

    #[test]
    fn stale_unlocked_record_is_reaped_on_scan() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = prepare_live_dir(tmp.path()).unwrap();
        let stale = dir.join("tui-999999-stale.lock");
        fs::write(&stale, r#"{"schema_version":1,"kind":"tui","pid":999999,"version":"0.114.0","compat_epoch":1}"#).unwrap();

        let live = scan_live_instances(tmp.path()).unwrap();
        assert!(live.is_empty());
        assert!(!stale.exists());
    }

    #[test]
    fn corrupt_locked_record_falls_back_conservatively_to_epoch_zero() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = prepare_live_dir(tmp.path()).unwrap();
        let path = dir.join("server-42-corrupt.lock");
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        file.try_lock_exclusive().unwrap();
        fs::write(&path, b"not json").unwrap();

        let live = scan_live_instances(tmp.path()).unwrap();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].kind, LiveKind::Server);
        assert_eq!(live[0].compat_epoch, 0);
        drop(file);
    }

    #[test]
    fn legacy_tui_lock_and_server_record_report_epoch_zero_and_deduplicate_with_live_guards() {
        let tmp = tempfile::tempdir().unwrap();
        let my_pid = std::process::id();
        let tui_lock = tmp.path().join(".cache/brain/workspaces/ws-1/tui.lock");
        fs::create_dir_all(tui_lock.parent().unwrap()).unwrap();
        fs::write(&tui_lock, format!("{my_pid}\n")).unwrap();

        let server_record = tmp.path().join(".cache/brain/server/process.json");
        fs::create_dir_all(server_record.parent().unwrap()).unwrap();
        let record = crate::server::lifecycle::ProcessRecord {
            pid: my_pid,
            port: 8787,
            generation: crate::server::lifecycle::ServerGeneration::new(),
            started_at: "2026-12-09T00:00:00Z".to_owned(),
        };
        fs::write(&server_record, serde_json::to_vec(&record).unwrap()).unwrap();

        let legacy_only = scan_live_instances(tmp.path()).unwrap();
        assert_eq!(legacy_only.len(), 2);
        assert!(legacy_only.iter().all(|i| i.compat_epoch == 0));

        let _tui_guard = LiveGuard::register_tui(tmp.path(), WorkspaceId::new(), "brain").unwrap();
        let _server_guard = LiveGuard::register_server(tmp.path()).unwrap();

        let deduped = scan_live_instances(tmp.path()).unwrap();
        assert_eq!(deduped.len(), 2);
        assert!(deduped.iter().all(|i| i.compat_epoch == RUNTIME_COMPAT_EPOCH));
    }
}
