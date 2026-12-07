//! The server's active-log pointer, retention trigger, and event log.

use std::fs::OpenOptions;
use std::io::Write as _;

use super::super::{ServerGeneration, ServerPaths};

pub(super) fn publish_active_log_pointer(paths: &ServerPaths, generation: ServerGeneration) {
    let pointer_path = crate::logging::index::server_active_log_path(paths);
    let write_pointer = move |files: &[crate::logging::SessionLogFile]| {
        let Some(current) = files.iter().find(|file| file.is_current) else {
            return;
        };
        let pointer = crate::logging::index::ActiveSessionPointer {
            pid: std::process::id(),
            generation: Some(generation.to_string()),
            started_at: current.started_at,
            current_path: current.path.clone(),
            files: files.to_vec(),
        };
        if let Err(error) = crate::logging::index::write_active_pointer(&pointer_path, &pointer) {
            crate::logging::log(format!(
                "shared-server active-log publish failed kind={:?}",
                error.kind()
            ));
        }
    };
    write_pointer(&crate::logging::session_files());
    crate::logging::set_on_session_change(Some(std::sync::Arc::new(write_pointer)));
}

pub(super) fn trigger_retention(paths: &ServerPaths) {
    let protected = crate::logging::path().into_iter().collect();
    crate::logging::retention::spawn_background_cleanup_if_due(
        crate::logging::default_logs_dir(),
        Some(paths.log()),
        protected,
    );
}

pub(super) fn append_log(paths: &ServerPaths, message: &str) {
    let line = format!("{} {message}\n", chrono::Utc::now().to_rfc3339());
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths.log())
        && fs2::FileExt::lock_exclusive(&file).is_ok()
    {
        let _ = file.write_all(line.as_bytes());
        let _ = fs2::FileExt::unlock(&file);
    }
}

/// Append one already-redacted event to the stream viewed by `brain server logs`.
#[cfg(not(test))]
pub(crate) fn append_event_log(message: &str) {
    append_event_log_to(&ServerPaths::default(), message);
}

#[cfg(not(test))]
fn append_event_log_to(paths: &ServerPaths, message: &str) {
    append_log(paths, message);
}
