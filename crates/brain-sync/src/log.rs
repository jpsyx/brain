//! Diagnostic logging for the engine, with no dependencies of its own.
//!
//! The host installs a [`LogSink`] that receives one finished line at a
//! time (Brain forwards it to its run log); the default sink drops every
//! line, so the engine stays silent in tests and embeddings that do not
//! care. Lines never carry file contents, credentials, or remote URLs:
//! they name phases, counts, durations, and error texts the caller already
//! surfaces.

use std::path::Path;

/// One finished log line at a time.
pub type LogSink = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

/// The largest `rcd.log` a daemon start leaves in place; past it the file
/// rotates to `rcd.log.prev` before `rclone rcd` spawns.
pub const RCD_LOG_MAX_BYTES: u64 = 10 * 1024 * 1024;

/// A sink that drops every line: the default everywhere.
#[must_use]
pub fn noop_sink() -> LogSink {
    std::sync::Arc::new(|_| {})
}

/// Send one line to `sink`.
pub fn log_line(sink: &LogSink, line: &str) {
    sink(line);
}

/// Rotate `path` to `<path>.prev` when it exceeds `max_bytes`.
///
/// True when a rotation happened. A missing file is not an error, and a
/// failed rotation is the caller's to log, never a reason to refuse to
/// start.
pub fn rotate_if_large(path: &Path, max_bytes: u64) -> std::io::Result<bool> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if !metadata.is_file() || metadata.len() <= max_bytes {
        return Ok(false);
    }
    let previous = path.with_extension("log.prev");
    match std::fs::rename(path, &previous) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_capturing_sink_receives_each_line_verbatim() {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&lines);
        let sink: LogSink = Arc::new(move |line: &str| {
            captured.lock().expect("lines").push(line.to_owned());
        });
        log_line(&sink, "brain-sync first");
        log_line(&sink, "brain-sync second");
        assert_eq!(
            lines.lock().expect("lines").as_slice(),
            ["brain-sync first", "brain-sync second"]
        );
    }
}
