//! Per-run logging in `~/.cache/brain/logs/`, with optional stdout
//! mirroring, size rotation, session file tracking, and a panic hook.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once, OnceLock};

pub mod error_fmt;
pub mod export;
pub mod index;
pub mod naming;
pub mod retention;
pub mod writer;

mod receiver_lifecycle;

pub use error_fmt::{format_error_chain, redact_argv};
pub use naming::{ProcessRole, daily_hook_log_path, default_logs_dir, logs_dir_from_home};
pub(crate) use writer::Logger;
pub use writer::SessionLogFile;

pub(crate) use receiver_lifecycle::{
    ReceiverDeliveryPhase, ReceiverLifecycleEvent, ReceiverLifecyclePhase, ReceiverLifecycleReason,
    ReceiverLifecycleRecovery,
};

static LOGGER: OnceLock<Mutex<Logger>> = OnceLock::new();
static NOTIFICATION_LOCK: Mutex<()> = Mutex::new(());
static CURRENT_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
static STDOUT_ENABLED: AtomicBool = AtomicBool::new(false);
static PANIC_HOOK: Once = Once::new();

/// How one process run opens its log.
#[derive(Debug, Clone)]
pub struct LogInitConfig {
    pub role: ProcessRole,
    pub workspace: Option<String>,
    pub verbose: bool,
    pub stdout: bool,
    pub logs_dir: Option<PathBuf>,
    pub max_file_bytes: Option<u64>,
}

/// Owns this run's verbose logger lifecycle.
pub struct Guard {
    path: PathBuf,
}

impl Drop for Guard {
    fn drop(&mut self) {
        log("brain end");
        if stdout_enabled() {
            let current = path().unwrap_or_else(|| self.path.clone());
            println!("verbose log: {}", current.display());
        }
    }
}

fn with_logger<R>(operation: impl FnOnce(&mut Logger) -> R) -> Option<R> {
    LOGGER.get().map(|mutex| {
        let mut logger = mutex
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        operation(&mut logger)
    })
}

fn set_current_path(path: PathBuf) {
    let mut current = CURRENT_PATH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *current = Some(path);
}

thread_local! {
    static IN_NOTIFICATION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PENDING_NOTIFICATION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct NotificationActiveGuard;

impl Drop for NotificationActiveGuard {
    fn drop(&mut self) {
        IN_NOTIFICATION.with(|flag| flag.set(false));
    }
}

fn invoke_notification(notification: Option<(writer::SessionChangeCallback, Vec<SessionLogFile>)>) {
    if notification.is_none() {
        return;
    }
    // A callback may itself log (for example when its sidecar write fails),
    // and that log may rotate and queue another notification on this same
    // thread. Never re-lock NOTIFICATION_LOCK there: mark the notification
    // pending and let the active invocation re-read and re-fire instead.
    if IN_NOTIFICATION.with(std::cell::Cell::get) {
        PENDING_NOTIFICATION.with(|flag| flag.set(true));
        return;
    }
    // Serialize callbacks so sidecar writes never race or reorder. Lock
    // order is always NOTIFICATION_LOCK -> LOGGER: re-read the latest
    // state briefly under LOGGER, release it, then invoke the callback
    // while still holding NOTIFICATION_LOCK.
    let _notification_guard = NOTIFICATION_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    IN_NOTIFICATION.with(|flag| flag.set(true));
    let _active = NotificationActiveGuard;
    let mut fallback = notification;
    // Bound re-fires so a callback that logs on every invocation still ends.
    for _ in 0..4 {
        PENDING_NOTIFICATION.with(|flag| flag.set(false));
        let latest =
            with_logger(|logger| (logger.on_session_change_callback(), logger.session_files()));
        if let Some((Some(callback), files)) = latest {
            callback(&files);
        } else if let Some((callback, files)) = fallback.take() {
            callback(&files);
        }
        if !PENDING_NOTIFICATION.with(std::cell::Cell::get) {
            break;
        }
    }
}

pub fn init(verbose: bool, stdout: bool) -> io::Result<Guard> {
    init_with(LogInitConfig {
        role: ProcessRole::Cli,
        workspace: None,
        verbose,
        stdout,
        logs_dir: None,
        max_file_bytes: None,
    })
}

pub fn init_with(config: LogInitConfig) -> io::Result<Guard> {
    STDOUT_ENABLED.store(config.verbose && config.stdout, Ordering::Relaxed);
    let logs_dir = config.logs_dir.unwrap_or_else(default_logs_dir);
    let max_file_bytes = config
        .max_file_bytes
        .unwrap_or(writer::DEFAULT_MAX_FILE_BYTES);
    let logger = Logger::create(
        &logs_dir,
        config.role,
        config.workspace.as_deref(),
        max_file_bytes,
    )?;
    let created_path = logger.current_path().to_path_buf();
    if LOGGER.set(Mutex::new(logger)).is_err() {
        // A logger is already installed for this process; do not leave the
        // just-created empty file behind.
        let _ = std::fs::remove_file(&created_path);
        let existing = path().unwrap_or(created_path);
        return Ok(Guard { path: existing });
    }
    set_current_path(created_path.clone());
    install_panic_hook();
    log(format!("brain start {}", env!("CARGO_PKG_VERSION")));
    Ok(Guard { path: created_path })
}

fn install_panic_hook() {
    PANIC_HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            log_panic(info);
            previous(info);
        }));
    });
}

fn log_panic(info: &std::panic::PanicHookInfo<'_>) {
    let payload = info.payload().downcast_ref::<&str>().map_or_else(
        || {
            info.payload()
                .downcast_ref::<String>()
                .map_or_else(|| "unknown panic".to_owned(), Clone::clone)
        },
        |text| (*text).to_owned(),
    );
    let location = info.location().map_or_else(
        || "unknown location".to_owned(),
        |location| {
            format!(
                "{}:{}:{}",
                location.file(),
                location.line(),
                location.column()
            )
        },
    );
    let message = format!("panic at {location}: {payload}").replace(['\n', '\r'], " ");
    let line = writer::format_log_line(&message);
    if let Some(mutex) = LOGGER.get()
        && let Ok(mut logger) = mutex.try_lock()
    {
        logger.write_formatted_line(&line);
        return;
    }
    // The logger lock is held (possibly by the panicking thread) or
    // poisoned: append directly so the panic is still recorded.
    if let Some(path) = CURRENT_PATH.try_lock().ok().and_then(|guard| guard.clone()) {
        use std::io::Write as _;
        if let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(&path) {
            let _ = writeln!(file, "{line}");
            let _ = file.flush();
        }
    }
    if stdout_enabled() {
        println!("{line}");
    }
}

/// Rename the open log file to the canonical workspace and record the
/// binding. A no-op when no logger is installed.
pub fn bind_workspace(canonical_workspace: &str, workspace_id: Option<&str>) {
    let outcome = with_logger(|logger| {
        logger.bind_workspace(canonical_workspace, workspace_id);
        (
            logger.current_path().to_path_buf(),
            logger.take_notification(),
        )
    });
    if let Some((current, notification)) = outcome {
        set_current_path(current);
        invoke_notification(notification);
    }
}

/// Register the callback fired (outside the logger lock) whenever the
/// session file list changes.
pub fn set_on_session_change(callback: Option<writer::SessionChangeCallback>) {
    let notification = with_logger(|logger| {
        logger.set_on_session_change(callback);
        logger.take_notification()
    })
    .flatten();
    invoke_notification(notification);
}

pub fn log(message: impl AsRef<str>) {
    let message = message.as_ref();
    #[cfg(test)]
    TEST_CAPTURE.with(|capture| {
        if let Some(lines) = capture.borrow_mut().as_mut() {
            lines.push(message.to_owned());
        }
    });
    let line = writer::format_log_line(message);
    let outcome = with_logger(|logger| {
        logger.write_formatted_line(&line);
        (
            logger.current_path().to_path_buf(),
            logger.take_notification(),
        )
    });
    if let Some((current, notification)) = outcome {
        set_current_path(current);
        invoke_notification(notification);
    }
    if stdout_enabled() {
        println!("{line}");
    }
}

/// Log an error with its full cause chain on one line.
pub fn log_error(context: &str, error: &anyhow::Error) {
    log(format!("{context}: {}", format_error_chain(error.as_ref())));
}

/// Emit one stable content-free receiver transition record.
pub(crate) fn log_receiver_lifecycle(event: ReceiverLifecycleEvent) {
    let line = event.to_string();
    #[cfg(test)]
    RECEIVER_LIFECYCLE_CAPTURE.with(|capture| {
        if let Some(records) = capture.borrow_mut().as_mut() {
            records.push(line.clone());
        }
    });
    #[cfg(not(test))]
    crate::server::lifecycle::append_event_log(&line);
    log(line);
}

/// The log file this process is currently writing.
#[must_use]
pub fn path() -> Option<PathBuf> {
    let current = CURRENT_PATH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    current.or_else(|| with_logger(|logger| logger.current_path().to_path_buf()))
}

/// Every file tracked for this session, plus the workspace daily hook log
/// when hooks wrote to it during this session.
#[must_use]
pub fn session_files() -> Vec<SessionLogFile> {
    let Some(mut files) = with_logger(|logger: &mut Logger| logger.session_files()) else {
        return Vec::new();
    };
    files.extend(index::daily_hook_session_files(&files));
    files
}

/// Register a related file (shared server, runner, or child log) as part
/// of this session.
pub fn register_related_file(file: SessionLogFile) {
    let notification = with_logger(|logger| {
        logger.register_related_file(file);
        logger.take_notification()
    })
    .flatten();
    invoke_notification(notification);
}

/// Stamp a related file as ended when its writer goes away.
pub fn mark_related_file_ended(path: &Path, ended_at: chrono::DateTime<chrono::Local>) {
    let notification = with_logger(|logger| {
        logger.mark_related_file_ended(path, ended_at);
        logger.take_notification()
    })
    .flatten();
    invoke_notification(notification);
}

pub fn set_stdout_enabled(enabled: bool) {
    STDOUT_ENABLED.store(enabled, Ordering::Relaxed);
}

fn stdout_enabled() -> bool {
    STDOUT_ENABLED.load(Ordering::Relaxed)
}

#[cfg(test)]
thread_local! {
    static TEST_CAPTURE: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
    static RECEIVER_LIFECYCLE_CAPTURE: std::cell::RefCell<Option<Vec<String>>> = const {
        std::cell::RefCell::new(None)
    };
}

#[cfg(test)]
pub(crate) fn capture_logs(operation: impl FnOnce()) -> Vec<String> {
    TEST_CAPTURE.with(|capture| {
        assert!(capture.borrow().is_none());
        *capture.borrow_mut() = Some(Vec::new());
    });
    operation();
    TEST_CAPTURE.with(|capture| capture.borrow_mut().take().unwrap())
}

#[cfg(test)]
pub(crate) fn capture_receiver_lifecycle(operation: impl FnOnce()) -> Vec<String> {
    RECEIVER_LIFECYCLE_CAPTURE.with(|capture| {
        assert!(
            capture.borrow().is_none(),
            "nested receiver lifecycle capture"
        );
        *capture.borrow_mut() = Some(Vec::new());
    });
    operation();
    RECEIVER_LIFECYCLE_CAPTURE.with(|capture| {
        capture
            .borrow_mut()
            .take()
            .expect("receiver lifecycle capture was active")
    })
}

#[cfg(test)]
mod tests;
