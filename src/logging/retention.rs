//! Non-blocking retention: 10 days, a 500 MiB cap, and `server.log`
//! size rotation, with symlink-safe, active-file-aware deletion.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use fs2::FileExt;

use super::naming::{ProcessRole, build_log_filename};
use super::writer::ensure_logs_dir;

pub const RETENTION_DAYS: i64 = 10;
pub const MAX_TOTAL_BYTES: u64 = 500 * 1024 * 1024;
pub const CLEANUP_INTERVAL_SECS: u64 = 6 * 60 * 60;
pub const CLI_CLEANUP_INTERVAL_SECS: u64 = 24 * 60 * 60;
pub const SERVER_LOG_ROTATE_BYTES: u64 = 10 * 1024 * 1024;

const RECENT_PROTECTION_SECS: u64 = 5 * 60;
const STAMP_FILE: &str = ".last-cleanup";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CleanupSummary {
    pub deleted_files: usize,
    pub freed_bytes: u64,
    pub errors: usize,
}

struct Candidate {
    path: PathBuf,
    modified: SystemTime,
    size_bytes: u64,
}

fn is_recent(modified: SystemTime, now: SystemTime) -> bool {
    now.duration_since(modified).map_or(true, |age| {
        age < Duration::from_secs(RECENT_PROTECTION_SECS)
    })
}

fn is_older_than(modified: SystemTime, now: SystemTime, max_age_secs: u64) -> bool {
    now.duration_since(modified)
        .is_ok_and(|age| age > Duration::from_secs(max_age_secs))
}

/// Run one retention sweep over the `.log` files directly inside
/// `logs_dir`.
///
/// Only regular files are considered (symlinks are never followed or
/// deleted), and protected or recently-modified files are always kept.
#[must_use]
#[allow(clippy::implicit_hasher)]
pub fn run_cleanup(
    logs_dir: &Path,
    now: SystemTime,
    max_age_secs: u64,
    max_total_bytes: u64,
    max_deletes: Option<usize>,
    protected: &HashSet<PathBuf>,
) -> CleanupSummary {
    let mut summary = CleanupSummary::default();
    let Ok(read_dir) = std::fs::read_dir(logs_dir) else {
        return summary;
    };
    let mut candidates: Vec<Candidate> = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "log") {
            continue;
        }
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            summary.errors += 1;
            continue;
        };
        if !metadata.file_type().is_file() {
            continue;
        }
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        candidates.push(Candidate {
            path,
            modified,
            size_bytes: metadata.len(),
        });
    }
    candidates.sort_by(|left, right| {
        left.modified
            .cmp(&right.modified)
            .then_with(|| left.path.cmp(&right.path))
    });

    let limit = max_deletes.unwrap_or(usize::MAX);
    let mut deleted: HashSet<PathBuf> = HashSet::new();
    let deletable = |candidate: &Candidate, deleted: &HashSet<PathBuf>| {
        !protected.contains(&candidate.path)
            && !deleted.contains(&candidate.path)
            && !is_recent(candidate.modified, now)
    };
    let delete_one =
        |candidate: &Candidate, summary: &mut CleanupSummary, deleted: &mut HashSet<PathBuf>| {
            match std::fs::remove_file(&candidate.path) {
                Ok(()) => {
                    summary.deleted_files += 1;
                    summary.freed_bytes = summary.freed_bytes.saturating_add(candidate.size_bytes);
                    deleted.insert(candidate.path.clone());
                }
                Err(_) => summary.errors += 1,
            }
        };

    for candidate in &candidates {
        if summary.deleted_files >= limit {
            break;
        }
        if deletable(candidate, &deleted) && is_older_than(candidate.modified, now, max_age_secs) {
            delete_one(candidate, &mut summary, &mut deleted);
        }
    }

    let remaining_total: u64 = candidates
        .iter()
        .filter(|candidate| !deleted.contains(&candidate.path))
        .map(|candidate| candidate.size_bytes)
        .sum();
    if remaining_total > max_total_bytes {
        let mut excess = remaining_total - max_total_bytes;
        for candidate in &candidates {
            if excess == 0 || summary.deleted_files >= limit {
                break;
            }
            if deletable(candidate, &deleted) {
                let size = candidate.size_bytes;
                delete_one(candidate, &mut summary, &mut deleted);
                excess = excess.saturating_sub(size);
            }
        }
    }
    summary
}

fn retention_max_age_secs() -> u64 {
    u64::try_from(RETENTION_DAYS).unwrap_or(10) * 24 * 60 * 60
}

fn cleanup_is_due(logs_dir: &Path, interval_secs: u64, now: SystemTime) -> bool {
    let stamp = logs_dir.join(STAMP_FILE);
    let Ok(metadata) = std::fs::metadata(&stamp) else {
        return true;
    };
    let Ok(modified) = metadata.modified() else {
        return true;
    };
    now.duration_since(modified)
        .is_ok_and(|age| age >= Duration::from_secs(interval_secs))
}

fn touch_stamp(logs_dir: &Path) {
    let stamp = logs_dir.join(STAMP_FILE);
    match std::fs::File::create(&stamp) {
        Ok(_) => {}
        Err(_) => {
            let _ = std::fs::write(&stamp, b"");
        }
    }
}

/// Run a sweep only when the `.last-cleanup` stamp is at least
/// `interval_secs` old. Returns `None` when throttled (or there is no logs
/// directory yet).
#[must_use]
#[allow(clippy::implicit_hasher)]
pub fn run_cleanup_if_due(
    logs_dir: &Path,
    interval_secs: u64,
    max_deletes: Option<usize>,
    protected: &HashSet<PathBuf>,
) -> Option<CleanupSummary> {
    if !logs_dir.is_dir() {
        return None;
    }
    let now = SystemTime::now();
    if !cleanup_is_due(logs_dir, interval_secs, now) {
        return None;
    }
    touch_stamp(logs_dir);
    let mut protected = protected.clone();
    protected.extend(super::index::collect_live_active_paths());
    let summary = run_cleanup(
        logs_dir,
        now,
        retention_max_age_secs(),
        MAX_TOTAL_BYTES,
        max_deletes,
        &protected,
    );
    if summary.deleted_files > 0 || summary.errors > 0 {
        super::log(format!(
            "logging cleanup deleted={} freed_bytes={} errors={}",
            summary.deleted_files, summary.freed_bytes, summary.errors
        ));
    }
    Some(summary)
}

/// Spawn a detached `brain-log-cleanup` thread when a sweep is due, so
/// long-lived processes never wait on filesystem cleanup.
#[allow(clippy::implicit_hasher)]
pub fn spawn_background_cleanup_if_due(
    logs_dir: PathBuf,
    server_log: Option<PathBuf>,
    protected: HashSet<PathBuf>,
) {
    let _ = std::thread::Builder::new()
        .name("brain-log-cleanup".to_owned())
        .spawn(move || {
            let _ = run_cleanup_if_due(&logs_dir, CLEANUP_INTERVAL_SECS, None, &protected);
            if let Some(server_log) = &server_log {
                let _ = rotate_server_log_if_large(server_log, &logs_dir, SERVER_LOG_ROTATE_BYTES);
            }
        });
}

/// Rotate an oversized `server.log` into `logs_dir` under an exclusive
/// lock, leaving a fresh empty `server.log` behind. Returns the archive
/// path when a rotation happened.
pub fn rotate_server_log_if_large(
    server_log: &Path,
    logs_dir: &Path,
    max_bytes: u64,
) -> io::Result<Option<PathBuf>> {
    let Ok(metadata) = std::fs::metadata(server_log) else {
        return Ok(None);
    };
    if !metadata.is_file() || metadata.len() <= max_bytes {
        return Ok(None);
    }
    let locked = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(server_log)?;
    locked.lock_exclusive()?;
    let result = rotate_locked(server_log, logs_dir, max_bytes);
    let _ = FileExt::unlock(&locked);
    result
}

fn rotate_locked(
    server_log: &Path,
    logs_dir: &Path,
    max_bytes: u64,
) -> io::Result<Option<PathBuf>> {
    let metadata = std::fs::metadata(server_log)?;
    if metadata.len() <= max_bytes {
        return Ok(None);
    }
    ensure_logs_dir(logs_dir)?;
    let started = chrono::Local::now();
    let pid = std::process::id();
    let mut suffix = 0_u32;
    let archive = loop {
        let candidate = logs_dir.join(build_log_filename(
            started,
            ProcessRole::Server,
            "global",
            pid,
            Some(suffix),
        ));
        if !candidate.exists() {
            break candidate;
        }
        suffix = suffix.checked_add(1).ok_or_else(|| {
            io::Error::new(io::ErrorKind::AlreadyExists, "no free server archive name")
        })?;
        if suffix > 999 {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "no free server archive name",
            ));
        }
    };
    std::fs::rename(server_log, &archive)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    match options.open(server_log) {
        Ok(_) => Ok(Some(archive)),
        Err(error) => {
            // Restore the original log if the fresh file cannot be created.
            let _ = std::fs::rename(&archive, server_log);
            Err(error)
        }
    }
}
