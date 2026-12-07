//! The file-backed run logger: owner-only files, size rotation, atomic
//! workspace rename, session history, and write-error recovery.

use std::fs::{File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Local, SecondsFormat};

use super::naming::{ProcessRole, build_log_filename, sanitize_workspace_slug};

/// Default per-file rotation threshold: 10 MiB.
pub const DEFAULT_MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;

/// Callback invoked with the full session file list after it changes.
pub type SessionChangeCallback = Arc<dyn Fn(&[SessionLogFile]) + Send + Sync>;

/// One log file that belongs to a running session.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SessionLogFile {
    pub path: PathBuf,
    pub role: ProcessRole,
    pub workspace: String,
    #[serde(with = "super::naming::serde_local_datetime")]
    pub started_at: DateTime<Local>,
    #[serde(with = "super::naming::serde_local_datetime_opt")]
    pub ended_at: Option<DateTime<Local>>,
    pub is_current: bool,
}

/// Format one stored log line with its timestamp prefix.
#[must_use]
pub fn format_log_line(message: &str) -> String {
    format!(
        "{} {message}",
        Local::now().to_rfc3339_opts(SecondsFormat::Nanos, false)
    )
}

/// Create `dir` (and parents) with owner-only permissions on Unix.
pub fn ensure_logs_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn open_new_log_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}

struct OpenedSegment {
    file: File,
    path: PathBuf,
    suffix: Option<u32>,
}

fn open_unique_segment(
    logs_dir: &Path,
    started: DateTime<Local>,
    role: ProcessRole,
    workspace_slug: &str,
    pid: u32,
    first_suffix: Option<u32>,
) -> io::Result<OpenedSegment> {
    let mut candidates: Vec<Option<u32>> = vec![first_suffix];
    let retry_start = first_suffix.map_or(1, |part| part.saturating_add(1));
    candidates.extend((retry_start..=999).map(Some));
    let mut last_error: Option<io::Error> = None;
    for suffix in candidates {
        let path = logs_dir.join(build_log_filename(started, role, workspace_slug, pid, suffix));
        match open_new_log_file(&path) {
            Ok(file) => return Ok(OpenedSegment { file, path, suffix }),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                last_error = Some(error);
            }
            Err(error) => return Err(error),
        }
    }
    Err(last_error.unwrap_or_else(|| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "no free run log filename in the logs directory",
        )
    }))
}

/// File-backed verbose logger for one process run.
pub struct Logger {
    file: File,
    logs_dir: PathBuf,
    role: ProcessRole,
    workspace_slug: String,
    pid: u32,
    max_file_bytes: u64,
    bytes_written: u64,
    part: u32,
    segment_suffix: Option<u32>,
    segment_started_at: DateTime<Local>,
    current_path: PathBuf,
    files: Vec<SessionLogFile>,
    dropped_lines: u64,
    last_error: Option<String>,
    on_session_change: Option<SessionChangeCallback>,
    session_dirty: bool,
}

impl Logger {
    /// Create a run log in `logs_dir` for the current process and time.
    pub fn create(
        logs_dir: &Path,
        role: ProcessRole,
        workspace: Option<&str>,
        max_file_bytes: u64,
    ) -> io::Result<Self> {
        Self::create_at(
            logs_dir,
            role,
            workspace,
            max_file_bytes,
            Local::now(),
            std::process::id(),
        )
    }

    /// Create a run log with an explicit start time and pid (deterministic
    /// for tests). A `max_file_bytes` of 0 disables rotation.
    pub fn create_at(
        logs_dir: &Path,
        role: ProcessRole,
        workspace: Option<&str>,
        max_file_bytes: u64,
        started_at: DateTime<Local>,
        pid: u32,
    ) -> io::Result<Self> {
        ensure_logs_dir(logs_dir)?;
        let workspace_slug = sanitize_workspace_slug(workspace.unwrap_or("global"));
        let opened = open_unique_segment(logs_dir, started_at, role, &workspace_slug, pid, None)?;
        let entry = SessionLogFile {
            path: opened.path.clone(),
            role,
            workspace: workspace_slug.clone(),
            started_at,
            ended_at: None,
            is_current: true,
        };
        Ok(Self {
            file: opened.file,
            logs_dir: logs_dir.to_path_buf(),
            role,
            workspace_slug,
            pid,
            max_file_bytes,
            bytes_written: 0,
            part: 1,
            segment_suffix: opened.suffix,
            segment_started_at: started_at,
            current_path: opened.path,
            files: vec![entry],
            dropped_lines: 0,
            last_error: None,
            on_session_change: None,
            session_dirty: false,
        })
    }

    /// Open one exact log file with rotation disabled.
    ///
    /// Kept for callers that write a predetermined file; the session history
    /// holds that single file.
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = open_new_log_file(path)?;
        let started_at = Local::now();
        let entry = SessionLogFile {
            path: path.to_path_buf(),
            role: ProcessRole::Unknown,
            workspace: "global".to_owned(),
            started_at,
            ended_at: None,
            is_current: true,
        };
        Ok(Self {
            file,
            logs_dir: path.parent().map_or_else(PathBuf::new, Path::to_path_buf),
            role: ProcessRole::Unknown,
            workspace_slug: "global".to_owned(),
            pid: std::process::id(),
            max_file_bytes: 0,
            bytes_written: 0,
            part: 1,
            segment_suffix: None,
            segment_started_at: started_at,
            current_path: path.to_path_buf(),
            files: vec![entry],
            dropped_lines: 0,
            last_error: None,
            on_session_change: None,
            session_dirty: false,
        })
    }

    /// The file currently being written.
    #[must_use]
    pub fn current_path(&self) -> &Path {
        &self.current_path
    }

    /// The directory segment files rotate into.
    #[must_use]
    pub fn logs_dir(&self) -> &Path {
        &self.logs_dir
    }

    /// Every file tracked for this session, oldest first.
    #[must_use]
    pub fn session_files(&self) -> Vec<SessionLogFile> {
        self.files.clone()
    }

    /// Register (or replace) a related session file, such as the shared
    /// server or runner log that belongs to this session.
    pub fn register_related_file(&mut self, file: SessionLogFile) {
        if let Some(existing) = self
            .files
            .iter_mut()
            .find(|existing| existing.path == file.path)
        {
            *existing = file;
        } else {
            self.files.push(file);
        }
        self.session_dirty = true;
    }

    /// Stamp a related file as ended, for example when its writer restarts.
    pub fn mark_related_file_ended(&mut self, path: &Path, ended_at: DateTime<Local>) {
        if let Some(existing) = self.files.iter_mut().find(|existing| existing.path == path) {
            existing.ended_at = Some(ended_at);
            existing.is_current = false;
            self.session_dirty = true;
        }
    }

    pub fn set_on_session_change(&mut self, callback: Option<SessionChangeCallback>) {
        self.session_dirty = callback.is_some();
        self.on_session_change = callback;
    }

    /// Take the pending session-change notification, if any. The caller
    /// invokes the callback after releasing any surrounding lock.
    #[must_use]
    pub fn take_notification(
        &mut self,
    ) -> Option<(SessionChangeCallback, Vec<SessionLogFile>)> {
        if !self.session_dirty {
            return None;
        }
        self.session_dirty = false;
        self.on_session_change
            .clone()
            .map(|callback| (callback, self.files.clone()))
    }

    /// Write one raw line exactly as supplied (no timestamp prefix).
    pub fn write(&mut self, message: &str) -> io::Result<()> {
        self.write_raw(message)
    }

    /// Write one already-formatted log line, recovering and rotating as
    /// needed. Never fails the caller: logging must not break the command.
    pub fn write_formatted_line(&mut self, line: &str) {
        match self.write_raw(line) {
            Ok(()) => self.report_recovered(),
            Err(error) => {
                self.last_error = Some(error.to_string());
                if self.try_recover() && self.write_raw(line).is_ok() {
                    self.report_recovered();
                } else {
                    self.dropped_lines = self.dropped_lines.saturating_add(1);
                }
            }
        }
        self.maybe_rotate();
    }

    /// Format `message` with a timestamp and write it.
    pub fn write_message(&mut self, message: &str) {
        self.write_formatted_line(&format_log_line(message));
    }

    /// Rename the open log file to the canonical workspace slug, keeping the
    /// same inode, then record the binding. A rename failure keeps writing
    /// to the original file and is itself logged.
    pub fn bind_workspace(&mut self, canonical_workspace: &str, workspace_id: Option<&str>) {
        let new_slug = sanitize_workspace_slug(canonical_workspace);
        if new_slug != self.workspace_slug {
            let target_name = build_log_filename(
                self.segment_started_at,
                self.role,
                &new_slug,
                self.pid,
                self.segment_suffix,
            );
            let mut target = self.logs_dir.join(&target_name);
            let mut suffix = self.segment_suffix.unwrap_or(0);
            while target.exists() && target != self.current_path && suffix < 999 {
                suffix += 1;
                target = self.logs_dir.join(build_log_filename(
                    self.segment_started_at,
                    self.role,
                    &new_slug,
                    self.pid,
                    Some(suffix),
                ));
            }
            if target != self.current_path {
                match std::fs::rename(&self.current_path, &target) {
                    Ok(()) => {
                        if let Some(entry) = self
                            .files
                            .iter_mut()
                            .find(|entry| entry.path == self.current_path)
                        {
                            entry.path.clone_from(&target);
                            entry.workspace.clone_from(&new_slug);
                        }
                        self.current_path = target;
                        self.workspace_slug = new_slug;
                        if suffix > 0 {
                            self.segment_suffix = Some(suffix);
                        }
                        self.session_dirty = true;
                    }
                    Err(error) => {
                        let note = format!(
                            "logging bind rename failed workspace={canonical_workspace} error={error}"
                        );
                        self.write_formatted_line(&format_log_line(&note));
                    }
                }
            }
        }
        let bound = format!(
            "workspace bound name={canonical_workspace} id={}",
            workspace_id.unwrap_or("none")
        );
        self.write_message(&bound);
    }

    fn write_raw(&mut self, line: &str) -> io::Result<()> {
        writeln!(self.file, "{line}")?;
        self.file.flush()?;
        self.bytes_written = self
            .bytes_written
            .saturating_add(u64::try_from(line.len()).unwrap_or(0).saturating_add(1));
        Ok(())
    }

    fn report_recovered(&mut self) {
        if self.dropped_lines == 0 {
            return;
        }
        let dropped = self.dropped_lines;
        let last_error = self.last_error.take().unwrap_or_else(|| "unknown".to_owned());
        self.dropped_lines = 0;
        let note = format_log_line(&format!(
            "logging write_recovered dropped_lines={dropped} last_error={last_error}"
        ));
        let _ = self.write_raw(&note);
    }

    fn try_recover(&mut self) -> bool {
        if ensure_logs_dir(&self.logs_dir).is_err() {
            return false;
        }
        let mut options = OpenOptions::new();
        options.append(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        match options.open(&self.current_path) {
            Ok(file) => {
                self.file = file;
                true
            }
            Err(_) => false,
        }
    }

    fn maybe_rotate(&mut self) {
        if self.max_file_bytes == 0 || self.bytes_written < self.max_file_bytes {
            return;
        }
        let next_part = self.part.saturating_add(1);
        let started = Local::now();
        let next_name = build_log_filename(
            started,
            self.role,
            &self.workspace_slug,
            self.pid,
            Some(next_part),
        );
        let footer = format_log_line(&format!(
            "logging rotating next={next_name} bytes={} part={next_part}",
            self.bytes_written
        ));
        let _ = self.write_raw(&footer);
        let opened = match open_unique_segment(
            &self.logs_dir,
            started,
            self.role,
            &self.workspace_slug,
            self.pid,
            Some(next_part),
        ) {
            Ok(opened) => opened,
            Err(error) => {
                let note = format_log_line(&format!(
                    "logging rotation failed error={error}; rotation disabled for this run"
                ));
                let _ = self.write_raw(&note);
                self.max_file_bytes = 0;
                return;
            }
        };
        let previous_name = self
            .current_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(entry) = self
            .files
            .iter_mut()
            .find(|entry| entry.path == self.current_path)
        {
            entry.ended_at = Some(started);
            entry.is_current = false;
        }
        let used_part = opened.suffix.unwrap_or(next_part);
        self.file = opened.file;
        self.current_path.clone_from(&opened.path);
        self.segment_suffix = opened.suffix;
        self.segment_started_at = started;
        self.part = used_part.max(2);
        self.bytes_written = 0;
        self.files.push(SessionLogFile {
            path: opened.path,
            role: self.role,
            workspace: self.workspace_slug.clone(),
            started_at: started,
            ended_at: None,
            is_current: true,
        });
        self.session_dirty = true;
        let header = format_log_line(&format!(
            "logging continued from={previous_name} part={} version={}",
            self.part,
            env!("CARGO_PKG_VERSION")
        ));
        let _ = self.write_raw(&header);
    }
}
