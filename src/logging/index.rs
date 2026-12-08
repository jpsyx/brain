//! Scanning, searching, and live-session pointers over the logs directory.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use brain_sync::durable::SyncDurably as _;
use chrono::{DateTime, Local, NaiveDate, TimeDelta};

use super::naming::{ProcessRole, daily_hook_log_path, parse_log_filename};
use super::writer::SessionLogFile;

/// One discovered log file and the facts filters and lists render.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LogFileEntry {
    pub path: PathBuf,
    #[serde(with = "super::naming::serde_naive_date")]
    pub date: NaiveDate,
    #[serde(with = "super::naming::serde_local_datetime")]
    pub started_at: DateTime<Local>,
    #[serde(with = "super::naming::serde_local_datetime_opt")]
    pub ended_at: Option<DateTime<Local>>,
    pub active: bool,
    pub role: ProcessRole,
    pub workspace: String,
    pub pid: Option<u32>,
    pub size_bytes: u64,
}

/// PID-verified pointer a live session publishes for `brain logs path`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ActiveSessionPointer {
    pub pid: u32,
    pub generation: Option<String>,
    #[serde(with = "super::naming::serde_local_datetime")]
    pub started_at: DateTime<Local>,
    pub current_path: PathBuf,
    pub files: Vec<SessionLogFile>,
}

static NEXT_TEMP_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn system_time_to_local(time: SystemTime) -> DateTime<Local> {
    DateTime::<Local>::from(time)
}

/// A short human size: bytes, then one-decimal KiB, MiB, or GiB.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} GiB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

/// Discover every `.log` file directly inside `logs_dir`, newest first.
///
/// Unparseable filenames fall back to role `unknown`, workspace `global`,
/// and their modification time. A missing directory yields no entries.
#[allow(clippy::implicit_hasher)]
pub fn discover_logs(
    logs_dir: &Path,
    active_paths: &HashSet<PathBuf>,
) -> io::Result<Vec<LogFileEntry>> {
    let read_dir = match std::fs::read_dir(logs_dir) {
        Ok(read_dir) => read_dir,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut entries = Vec::new();
    for entry in read_dir {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "log") {
            continue;
        }
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let modified_local = system_time_to_local(modified);
        let active = active_paths.contains(&path);
        let file_name = entry.file_name().to_string_lossy().into_owned();
        let parsed = parse_log_filename(&file_name);
        let (started_at, date, role, workspace, pid) = parsed.as_ref().map_or_else(
            || {
                (
                    modified_local,
                    modified_local.date_naive(),
                    ProcessRole::Unknown,
                    "global".to_owned(),
                    None,
                )
            },
            |parsed| {
                (
                    parsed.started_at,
                    parsed.date,
                    parsed.role,
                    parsed.workspace.clone(),
                    parsed.pid,
                )
            },
        );
        entries.push(LogFileEntry {
            path,
            date,
            started_at,
            ended_at: if active { None } else { Some(modified_local) },
            active,
            role,
            workspace,
            pid,
            size_bytes: metadata.len(),
        });
    }
    entries.sort_by(|left, right| {
        right
            .started_at
            .cmp(&left.started_at)
            .then_with(|| right.ended_at.cmp(&left.ended_at))
            .then_with(|| left.path.cmp(&right.path))
    });
    Ok(entries)
}

/// Multi-word case-insensitive match: every word must hit the entry's date
/// (`today` / `yesterday` included), time range, role, workspace, filename,
/// or pid.
#[must_use]
pub fn matches_query(entry: &LogFileEntry, words: &[String], today: NaiveDate) -> bool {
    words.iter().all(|word| {
        let word = word.trim().to_ascii_lowercase();
        if word.is_empty() {
            return true;
        }
        if word == "today" {
            return entry.date == today;
        }
        if word == "yesterday" {
            return today
                .checked_sub_signed(TimeDelta::days(1))
                .is_some_and(|yesterday| entry.date == yesterday);
        }
        let end_label = entry.ended_at.map_or_else(
            || "now".to_owned(),
            |ended| ended.format("%H:%M").to_string(),
        );
        let end_full = entry.ended_at.map_or_else(
            || "now".to_owned(),
            |ended| ended.format("%H:%M:%S").to_string(),
        );
        let haystacks = [
            entry.date.format("%Y-%m-%d").to_string(),
            entry.started_at.format("%H:%M").to_string(),
            entry.started_at.format("%H:%M:%S").to_string(),
            format!("{}-{}", entry.started_at.format("%H:%M"), end_label),
            format!("{}-{}", entry.started_at.format("%H:%M:%S"), end_full),
            entry.role.as_str().to_owned(),
            entry.role.display_label().to_ascii_lowercase(),
            entry.workspace.to_ascii_lowercase(),
            entry
                .path
                .file_name()
                .map(|name| name.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default(),
            entry.pid.map_or_else(String::new, |pid| pid.to_string()),
            entry.pid.map_or_else(String::new, |pid| format!("p{pid}")),
        ];
        haystacks.iter().any(|haystack| haystack.contains(&word))
    })
}

/// Write a session pointer atomically (temp file in the same directory,
/// then rename) with owner-only permissions.
pub fn write_active_pointer(path: &Path, pointer: &ActiveSessionPointer) -> io::Result<()> {
    use std::io::Write as _;

    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        super::writer::ensure_logs_dir(parent)?;
    }
    let seq = NEXT_TEMP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_path = path.with_extension(format!("json.tmp-{}-{seq}", std::process::id()));
    let bytes = serde_json::to_vec_pretty(pointer).map_err(io::Error::other)?;
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&temp_path)?;
        file.write_all(&bytes)?;
        file.sync_durably()?;
    }
    std::fs::rename(&temp_path, path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// Read a session pointer only while its recorded pid is alive.
#[must_use]
pub fn read_live_active_pointer(path: &Path) -> Option<ActiveSessionPointer> {
    let bytes = std::fs::read(path).ok()?;
    let pointer: ActiveSessionPointer = serde_json::from_slice(&bytes).ok()?;
    pid_is_alive(pointer.pid).then_some(pointer)
}

/// Remove a session pointer, ignoring a missing file.
pub fn remove_active_pointer(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// True when a process with `pid` exists (signal 0 probe).
#[must_use]
pub fn pid_is_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        use nix::errno::Errno;
        use nix::sys::signal::kill;
        use nix::unistd::Pid;
        let raw = i32::try_from(pid).unwrap_or(0);
        if raw <= 0 {
            return false;
        }
        match kill(Pid::from_raw(raw), None) {
            Ok(()) | Err(Errno::EPERM) => true,
            Err(_) => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// `~/.cache/brain/workspaces/<uuid>/active-logs.json`.
#[must_use]
pub fn workspace_active_logs_path(workspace_paths: &crate::workspace::WorkspacePaths) -> PathBuf {
    workspace_paths.cache_dir().join("active-logs.json")
}

/// `~/.cache/brain/server/active-log.json`.
#[must_use]
pub fn server_active_log_path(server_paths: &crate::server::lifecycle::ServerPaths) -> PathBuf {
    server_paths.directory().join("active-log.json")
}

/// `~/.cache/brain/workspaces/<uuid>/sync-v2/active-log.json`.
#[must_use]
pub fn runner_active_log_path(workspace_paths: &crate::workspace::WorkspacePaths) -> PathBuf {
    workspace_paths.sync_v2_dir().join("active-log.json")
}

fn insert_pointer_paths(paths: &mut HashSet<PathBuf>, pointer: &ActiveSessionPointer) {
    paths.insert(pointer.current_path.clone());
    for file in &pointer.files {
        if file.is_current || file.ended_at.is_none() {
            paths.insert(file.path.clone());
        }
    }
}

/// Live log paths from the given PID-verified pointer files.
#[must_use]
#[allow(clippy::implicit_hasher)]
pub fn collect_live_active_paths_from(pointer_paths: &[PathBuf]) -> HashSet<PathBuf> {
    let mut paths = HashSet::new();
    for pointer_path in pointer_paths {
        if let Some(pointer) = read_live_active_pointer(pointer_path) {
            insert_pointer_paths(&mut paths, &pointer);
        }
    }
    paths
}

/// Live log paths machine-wide: the shared server pointer plus every
/// registered workspace's shell and runner pointers, PID-verified.
#[must_use]
#[allow(clippy::implicit_hasher)]
pub fn collect_live_active_paths() -> HashSet<PathBuf> {
    let mut pointer_paths = vec![server_active_log_path(
        &crate::server::lifecycle::ServerPaths::default(),
    )];
    let store = crate::workspace::RegistryStore::real();
    if let Ok(registry) = crate::workspace::RegistryStore::load_readable(store.path()) {
        let home = std::env::var_os("HOME").map_or_else(PathBuf::new, PathBuf::from);
        for record in registry.workspaces.values() {
            let paths = crate::workspace::WorkspacePaths::new(&home, record.workspace_id);
            pointer_paths.push(workspace_active_logs_path(&paths));
            pointer_paths.push(runner_active_log_path(&paths));
        }
    }
    collect_live_active_paths_from(&pointer_paths)
}

/// Daily hook logs this session's workspace hooks wrote to, one entry per
/// day from the session start through today.
pub(crate) fn daily_hook_session_files(files: &[SessionLogFile]) -> Vec<SessionLogFile> {
    daily_hook_session_files_at(files, Local::now().date_naive())
}

pub(crate) fn daily_hook_session_files_at(
    files: &[SessionLogFile],
    today: NaiveDate,
) -> Vec<SessionLogFile> {
    let Some(current) = files.iter().find(|file| file.is_current) else {
        return Vec::new();
    };
    let Some(started) = files.iter().map(|file| file.started_at).min() else {
        return Vec::new();
    };
    let Some(logs_dir) = current.path.parent().map(Path::to_path_buf) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut date = started.date_naive();
    // Cap the span so a clock jump cannot make this loop unbounded.
    for _ in 0..=31 {
        if date > today {
            break;
        }
        let candidate = daily_hook_log_path(&logs_dir, &current.workspace, date);
        if !files.iter().any(|file| file.path == candidate)
            && let Ok(metadata) = std::fs::metadata(&candidate)
            && metadata.len() > 0
            && let Ok(modified) = metadata.modified()
            && DateTime::<Local>::from(modified) >= started
        {
            found.push(SessionLogFile {
                path: candidate,
                role: ProcessRole::Hook,
                workspace: current.workspace.clone(),
                started_at: started,
                ended_at: None,
                is_current: false,
            });
        }
        let Some(next) = date.checked_add_signed(TimeDelta::days(1)) else {
            break;
        };
        date = next;
    }
    found
}
