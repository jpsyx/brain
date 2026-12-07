//! The `active-logs.json` sidecar: companion adoption, publication, and
//! retention kickoff for this TUI session.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

/// Publish this session's `active-logs.json` sidecar, adopt any live shared
/// server / sync-runner companion logs, keep the sidecar fresh on every
/// rotation or companion change, and kick off non-blocking retention.
pub(super) fn publish_active_logs_sidecar(workspace_paths: &crate::workspace::WorkspacePaths) {
    let server_paths = crate::server::lifecycle::ServerPaths::default();
    for pointer_path in [
        crate::logging::index::server_active_log_path(&server_paths),
        crate::logging::index::runner_active_log_path(workspace_paths),
    ] {
        if let Some(pointer) = crate::logging::index::read_live_active_pointer(&pointer_path) {
            crate::logging::log(format!(
                "tui logs companion adopted role_files={} pid={}",
                pointer.files.len(),
                pointer.pid
            ));
            for file in pointer.files {
                crate::logging::register_related_file(file);
            }
        }
    }
    let active_logs_path = crate::logging::index::workspace_active_logs_path(workspace_paths);
    let session_started = crate::logging::session_files()
        .iter()
        .map(|file| file.started_at)
        .min()
        .unwrap_or_else(chrono::Local::now);
    let pid = std::process::id();
    let write_sidecar = {
        let active_logs_path = active_logs_path.clone();
        move |files: &[crate::logging::SessionLogFile]| {
            let Some(current) = files.iter().find(|file| file.is_current) else {
                return;
            };
            let pointer = crate::logging::index::ActiveSessionPointer {
                pid,
                generation: None,
                started_at: session_started,
                current_path: current.path.clone(),
                files: files.to_vec(),
            };
            if let Err(error) =
                crate::logging::index::write_active_pointer(&active_logs_path, &pointer)
            {
                crate::logging::log(format!(
                    "tui active-logs sidecar write failed error={error}"
                ));
            }
        }
    };
    crate::logging::set_on_session_change(Some(Arc::new(write_sidecar)));
    write_active_logs_sidecar_now(&active_logs_path, pid, session_started);
    let protected: HashSet<PathBuf> = crate::logging::session_files()
        .into_iter()
        .map(|file| file.path)
        .collect();
    let logs_dir = crate::logging::path()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(crate::logging::default_logs_dir);
    crate::logging::retention::spawn_background_cleanup_if_due(
        logs_dir,
        Some(server_paths.log()),
        protected,
    );
    crate::logging::log("tui active-logs sidecar published; retention cleanup scheduled");
}

fn write_active_logs_sidecar_now(
    active_logs_path: &std::path::Path,
    pid: u32,
    session_started: chrono::DateTime<chrono::Local>,
) {
    let files = crate::logging::session_files();
    let Some(current) = files.iter().find(|file| file.is_current) else {
        crate::logging::log("tui active-logs sidecar skipped: no current log file");
        return;
    };
    let pointer = crate::logging::index::ActiveSessionPointer {
        pid,
        generation: None,
        started_at: session_started,
        current_path: current.path.clone(),
        files,
    };
    if let Err(error) = crate::logging::index::write_active_pointer(active_logs_path, &pointer) {
        crate::logging::log(format!(
            "tui active-logs sidecar write failed error={error}"
        ));
    }
}
