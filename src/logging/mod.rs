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

fn invoke_notification(notification: Option<(writer::SessionChangeCallback, Vec<SessionLogFile>)>) {
    if notification.is_none() {
        return;
    }
    // Serialize callbacks so sidecar writes never race or reorder. Lock
    // order is always NOTIFICATION_LOCK -> LOGGER: re-read the latest
    // state briefly under LOGGER, release it, then invoke the callback
    // while still holding NOTIFICATION_LOCK.
    let _notification_guard = NOTIFICATION_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let latest =
        with_logger(|logger| (logger.on_session_change_callback(), logger.session_files()));
    if let Some((Some(callback), files)) = latest {
        callback(&files);
    } else if let Some((callback, files)) = notification {
        callback(&files);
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
    files.extend(daily_hook_session_files(&files));
    files
}

fn daily_hook_session_files(files: &[SessionLogFile]) -> Vec<SessionLogFile> {
    daily_hook_session_files_at(files, chrono::Local::now().date_naive())
}

fn daily_hook_session_files_at(
    files: &[SessionLogFile],
    today: chrono::NaiveDate,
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
            && chrono::DateTime::<chrono::Local>::from(modified) >= started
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
        let Some(next) = date.checked_add_signed(chrono::TimeDelta::days(1)) else {
            break;
        };
        date = next;
    }
    found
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
mod tests {
    use super::*;
    use std::io::Read as _;

    #[test]
    fn receiver_lifecycle_records_have_stable_content_free_fields() {
        let cases = [
            (
                ReceiverLifecycleEvent::ingress(Some(4)),
                "receiver lifecycle event=ingress phase=queued queue_depth=4",
            ),
            (
                ReceiverLifecycleEvent::claim(Some(3)),
                "receiver lifecycle event=claim phase=claimed queue_depth=3",
            ),
            (
                ReceiverLifecycleEvent::launch(ReceiverLifecycleRecovery::NotActive),
                "receiver lifecycle event=launch phase=launched recovery=not-active",
            ),
            (
                ReceiverLifecycleEvent::observation(ReceiverLifecyclePhase::Accepted),
                "receiver lifecycle event=acceptance phase=accepted",
            ),
            (
                ReceiverLifecycleEvent::observation(ReceiverLifecyclePhase::Processing),
                "receiver lifecycle event=progress phase=processing",
            ),
            (
                ReceiverLifecycleEvent::recovery(
                    ReceiverLifecyclePhase::Retrying,
                    ReceiverLifecycleRecovery::Active {
                        ordinal: 2,
                        limit: 3,
                    },
                    ReceiverLifecycleReason::AcceptedStall,
                ),
                "receiver lifecycle event=recovery phase=retrying recovery=2/3 reason=accepted-stall",
            ),
            (
                ReceiverLifecycleEvent::answer_ready(Some(1)),
                "receiver lifecycle event=answer-readiness phase=answer-ready cleanup_gated=1",
            ),
            (
                ReceiverLifecycleEvent::cleanup_promotion(Some(0)),
                "receiver lifecycle event=cleanup-promotion delivery_phase=ready cleanup_gated=0",
            ),
            (
                ReceiverLifecycleEvent::delivery_result(
                    ReceiverDeliveryPhase::Retrying,
                    ReceiverLifecycleReason::TransportUnavailable,
                ),
                "receiver lifecycle event=delivery-result delivery_phase=retrying reason=transport-unavailable",
            ),
            (
                ReceiverLifecycleEvent::terminal(
                    ReceiverLifecyclePhase::Done,
                    Some(0),
                    ReceiverLifecycleReason::ProviderAcknowledged,
                ),
                "receiver lifecycle event=terminal-advancement phase=done queue_depth=0 reason=provider-acknowledged",
            ),
        ];

        for (event, expected) in cases {
            assert_eq!(event.to_string(), expected);
        }
    }

    #[test]
    fn receiver_lifecycle_enrichment_failure_is_explicit_without_losing_core_events() {
        let cases = [
            (
                ReceiverLifecycleEvent::ingress(None),
                "receiver lifecycle event=ingress phase=queued queue_depth=unavailable",
            ),
            (
                ReceiverLifecycleEvent::launch(ReceiverLifecycleRecovery::Unavailable),
                "receiver lifecycle event=launch phase=launched recovery=unavailable",
            ),
            (
                ReceiverLifecycleEvent::recovery(
                    ReceiverLifecyclePhase::Retrying,
                    ReceiverLifecycleRecovery::Unavailable,
                    ReceiverLifecycleReason::AcceptedStall,
                ),
                "receiver lifecycle event=recovery phase=retrying recovery=unavailable reason=accepted-stall",
            ),
            (
                ReceiverLifecycleEvent::answer_ready(None),
                "receiver lifecycle event=answer-readiness phase=answer-ready cleanup_gated=unavailable",
            ),
            (
                ReceiverLifecycleEvent::cleanup_promotion(None),
                "receiver lifecycle event=cleanup-promotion delivery_phase=ready cleanup_gated=unavailable",
            ),
            (
                ReceiverLifecycleEvent::terminal(
                    ReceiverLifecyclePhase::Failed,
                    None,
                    ReceiverLifecycleReason::InvalidRequest,
                ),
                "receiver lifecycle event=terminal-advancement phase=failed queue_depth=unavailable reason=invalid-request",
            ),
        ];

        for (event, expected) in cases {
            assert_eq!(event.to_string(), expected);
        }
    }

    #[test]
    fn receiver_lifecycle_types_cannot_carry_private_identity_or_content() {
        let rendered = format!(
            "{:?}",
            ReceiverLifecycleEvent::delivery_result(
                ReceiverDeliveryPhase::Acknowledged,
                ReceiverLifecycleReason::ProviderAcknowledged,
            )
        );

        for private in [
            "private-workspace",
            "private-actor",
            "private-job-id",
            "private-prompt",
            "private-answer",
            "/private/state.db",
        ] {
            assert!(!rendered.contains(private));
        }
    }

    #[test]
    fn default_logs_dir_is_under_home_cache() {
        let home = std::path::Path::new("/home/tester");
        assert_eq!(
            logs_dir_from_home(home),
            home.join(".cache").join("brain").join("logs")
        );
    }

    #[test]
    fn daily_hook_files_span_midnight_and_every_day_between() {
        use chrono::TimeZone as _;
        let directory = tempfile::tempdir().unwrap();
        let started = chrono::Local
            .with_ymd_and_hms(2026, 12, 5, 23, 30, 0)
            .single()
            .expect("unambiguous");
        // Hook files must have mtime >= started; write them now (real now is
        // after the fixture start) and pass an explicit `today`.
        for (day, contents) in [(5, "day one\n"), (6, "day two\n"), (7, "day three\n")] {
            let date = chrono::NaiveDate::from_ymd_opt(2026, 12, day).expect("date");
            std::fs::write(
                daily_hook_log_path(directory.path(), "brain", date),
                contents,
            )
            .unwrap();
        }
        let files = vec![SessionLogFile {
            path: directory.path().join("run.log"),
            role: ProcessRole::Tui,
            workspace: "brain".to_owned(),
            started_at: started,
            ended_at: None,
            is_current: true,
        }];
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).expect("today");
        let found = daily_hook_session_files_at(&files, today);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found.iter().all(|file| file.role == ProcessRole::Hook));
        assert!(found.iter().all(|file| !file.is_current));
    }

    #[test]
    fn logger_writes_lines_to_the_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("run.log");
        let mut logger = Logger::open(&path).unwrap();

        logger.write("hello world").unwrap();

        let mut text = String::new();
        std::fs::File::open(path)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert!(text.contains("hello world"), "{text}");
    }

    #[test]
    fn argv_redaction_covers_separate_and_assignment_style_private_values() {
        let argv = [
            "brain",
            "receiver",
            "setup",
            "--public-url=https://private-origin.example.test",
            "--twilio-auth-token",
            "token-separate",
            "--phone=+12125550100",
            "--email",
            "private@example.test",
            "--response-email=response@example.test",
        ]
        .map(str::to_owned);

        let redacted = redact_argv(&argv);

        let text = format!("{redacted:?}");
        for private in [
            "private-origin.example.test",
            "token-separate",
            "+12125550100",
            "private@example.test",
            "response@example.test",
        ] {
            assert!(!text.contains(private), "leaked {private}: {text}");
        }
        assert_eq!(redacted[3], "--public-url=[REDACTED]");
        assert_eq!(redacted[5], "[REDACTED]");
        assert_eq!(redacted[6], "--phone=[REDACTED]");
    }

    #[test]
    fn argv_redaction_covers_both_forms_of_the_b2_credential_flags() {
        let argv = [
            "brain",
            "sync",
            "setup",
            "--b2-bucket",
            "fixture-bucket",
            "--b2-key-id",
            "key-id-separate",
            "--b2-app-key",
            "app-key-separate",
            "--b2-key-id=key-id-assigned",
            "--b2-app-key=app-key-assigned",
        ]
        .map(str::to_owned);

        let redacted = redact_argv(&argv);

        let text = format!("{redacted:?}");
        for private in [
            "key-id-separate",
            "app-key-separate",
            "key-id-assigned",
            "app-key-assigned",
        ] {
            assert!(!text.contains(private), "leaked {private}: {text}");
        }
        assert_eq!(redacted[4], "fixture-bucket");
        assert_eq!(redacted[5], "--b2-key-id");
        assert_eq!(redacted[6], "[REDACTED]");
        assert_eq!(redacted[8], "[REDACTED]");
        assert_eq!(redacted[9], "--b2-key-id=[REDACTED]");
        assert_eq!(redacted[10], "--b2-app-key=[REDACTED]");
    }

    #[test]
    fn argv_redaction_covers_receiver_set_assignments_without_hiding_safe_values() {
        let argv = [
            "brain",
            "-w",
            "family",
            "receiver",
            "set",
            "twilio_auth_token=set-secret",
            "--verbose",
        ]
        .map(str::to_owned);

        assert_eq!(
            redact_argv(&argv),
            [
                "brain",
                "-w",
                "family",
                "receiver",
                "set",
                "twilio_auth_token=[REDACTED]",
                "--verbose",
            ]
        );
    }

    #[test]
    fn argv_logging_boundary_uses_env_sensitivity_for_nested_agent_credentials() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("argv.log");
        let mut logger = Logger::open(&path).unwrap();
        let argv = [
            "brain",
            "env",
            "set",
            r#"agent_capabilities={"mcps":{"search":{"credentials":{"token":"top-level-secret"}}}}"#,
            "agent_capabilities.mcps.search.credentials.bearer_token=nested-secret",
            "codex_cmd=codex --safe",
        ]
        .map(str::to_owned);

        logger
            .write(&format!("argv {:?}", redact_argv(&argv)))
            .unwrap();

        let contents = std::fs::read_to_string(path).unwrap();
        assert!(!contents.contains("top-level-secret"), "{contents}");
        assert!(!contents.contains("nested-secret"), "{contents}");
        assert!(contents.contains("codex_cmd=codex --safe"), "{contents}");
    }

    #[cfg(unix)]
    #[test]
    fn logger_creates_a_private_run_log() {
        use std::os::unix::fs::PermissionsExt as _;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("private.log");
        let _logger = Logger::open(&path).unwrap();

        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
