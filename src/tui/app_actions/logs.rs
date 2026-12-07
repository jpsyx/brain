//! External log actions always target this TUI run, independent of main view.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::logging::{ProcessRole, SessionLogFile};
use crate::tui::modal_state::{LogCopyStatus, LogPathModalState, LogSearchState};
use crate::tui::overlay::{Overlay, open_overlay};
use crate::tui::{App, modal_state::FlashKind};

impl App {
    pub(super) fn export_brain_logs(&mut self, copy: bool) {
        let result: Result<()> = (|| {
            let active_path = crate::logging::path();
            let path = active_path
                .as_deref()
                .or_else(|| self.context.log_path())
                .context("this run has no log file")?;
            if copy {
                crate::logging::log("copy recent brain logs requested");
                let text = crate::logging::export::recent_logs(path)?;
                crate::open_target::copy_text_to_clipboard(&text)
            } else {
                crate::logging::log("open brain log as text file requested");
                crate::open_target::open_text_file(path)
            }
        })();
        match result {
            Ok(()) => self.status.set_flash(FlashKind::Info(if copy {
                "✓ Copied recent brain logs (up to 2,000 lines)".to_owned()
            } else {
                "✓ Opened brain log file in a text editor".to_owned()
            })),
            Err(error) => {
                crate::logging::log(format!("brain log export failed copy={copy}: {error:#}"));
                self.status.set_error(if self.context.log_path().is_none() {
                    "No log file is available for this Brain run.".to_owned()
                } else if copy {
                    "Could not copy logs. Check clipboard access; choose 'Show brain logs' for details.".to_owned()
                } else {
                    "Could not open the log file. Check your text editor; choose 'Show brain logs' for details.".to_owned()
                });
            }
        }
    }

    /// Copy the exact log file this session is writing and show every file
    /// the session owns. Without an installed logger (unit tests), the
    /// context's log path stands in as the single session file.
    pub(crate) fn open_copy_log_path_modal(&mut self) {
        crate::logging::log("palette request copy current log path");
        let files = self.session_log_files();
        let current_path = files
            .iter()
            .find(|file| file.is_current)
            .map(|file| file.path.clone())
            .or_else(|| self.context.log_path().map(Path::to_path_buf));
        let copy_status = current_path.as_deref().map_or_else(
            || LogCopyStatus::Failed {
                reason: "this run has no log file".to_owned(),
            },
            LogCopyStatus::for_path,
        );
        open_overlay(
            &mut self.overlay,
            Overlay::LogPath(LogPathModalState::new(files, copy_status)),
        );
    }

    /// Open the historical log picker over the logs directory.
    pub(crate) fn open_log_search_modal(&mut self) {
        crate::logging::log("palette request search brain logs");
        let logs_dir = self
            .context
            .log_path()
            .and_then(|path| path.parent().map(Path::to_path_buf))
            .unwrap_or_else(crate::logging::default_logs_dir);
        let mut active_paths: HashSet<PathBuf> = crate::logging::session_files()
            .into_iter()
            .filter(|file| file.is_current || file.ended_at.is_none())
            .map(|file| file.path)
            .collect();
        if let Some(path) = crate::logging::path() {
            active_paths.insert(path);
        }
        if let Some(path) = self.context.log_path() {
            active_paths.insert(path.to_path_buf());
        }
        let entries = crate::logging::index::discover_logs(&logs_dir, &active_paths)
            .unwrap_or_else(|error| {
                crate::logging::log(format!("discover brain logs failed: {error}"));
                Vec::new()
            });
        open_overlay(
            &mut self.overlay,
            Overlay::LogSearch(LogSearchState::new(entries)),
        );
    }

    fn session_log_files(&self) -> Vec<SessionLogFile> {
        let files = crate::logging::session_files();
        if !files.is_empty() {
            return files;
        }
        self.context
            .log_path()
            .map(|path| {
                vec![SessionLogFile {
                    path: path.to_path_buf(),
                    role: ProcessRole::Tui,
                    workspace: self.context.workspace().name().as_str().to_owned(),
                    started_at: file_started_at(path),
                    ended_at: None,
                    is_current: true,
                }]
            })
            .unwrap_or_default()
    }
}

fn file_started_at(path: &Path) -> chrono::DateTime<chrono::Local> {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.created().or_else(|_| metadata.modified()))
        .map_or_else(
            |_| chrono::Local::now(),
            chrono::DateTime::<chrono::Local>::from,
        )
}
