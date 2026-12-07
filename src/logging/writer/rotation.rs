//! Segment opening with collision retry, and size-based rotation.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};

use super::super::naming::{ProcessRole, build_log_filename, sanitize_workspace_slug};
use super::{Logger, SessionLogFile, format_log_line};

pub(super) fn open_new_log_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}

pub(super) struct OpenedSegment {
    pub(super) file: File,
    pub(super) path: PathBuf,
    pub(super) suffix: Option<u32>,
}

pub(super) fn open_unique_segment(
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
        let path = logs_dir.join(build_log_filename(
            started,
            role,
            workspace_slug,
            pid,
            suffix,
        ));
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

impl Logger {
    pub(super) fn maybe_rotate(&mut self) {
        if self.max_file_bytes == 0 || self.bytes_written < self.max_file_bytes {
            return;
        }
        let next_part = self.part.saturating_add(1);
        let started = Local::now();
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
        let actual_name = opened
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let actual_part = opened.suffix.unwrap_or(next_part);
        let footer = format_log_line(&format!(
            "logging rotating next={actual_name} bytes={} part={actual_part}",
            self.bytes_written
        ));
        let _ = self.write_raw(&footer);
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
}
