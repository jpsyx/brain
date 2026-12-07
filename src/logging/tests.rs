//! Unit tests for the logging facade: lifecycle records, hook files,
//! argv redaction, and the file-backed writer.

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
    let found = index::daily_hook_session_files_at(&files, today);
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

#[test]
fn session_change_callback_may_log_across_rotation_without_deadlocking() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
    use std::sync::mpsc;
    use std::time::Duration;

    let (done_tx, done_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let directory = tempfile::tempdir().unwrap();
        let _guard = init_with(LogInitConfig {
            role: ProcessRole::Tui,
            workspace: Some("brain".to_owned()),
            verbose: false,
            stdout: false,
            logs_dir: Some(directory.path().join("logs")),
            max_file_bytes: Some(512),
        })
        .unwrap();
        let logged = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&logged);
        set_on_session_change(Some(Arc::new(move |_files| {
            if !seen.swap(true, AtomicOrdering::Relaxed) {
                // Logging from inside the callback rotates the tiny file,
                // which queues another session-change notification.
                log(format!("callback payload {}", "x".repeat(600)));
            }
        })));
        log(format!("trigger payload {}", "y".repeat(600)));
        let file_count = session_files().len();
        set_on_session_change(None);
        let _ = done_tx.send((logged.load(AtomicOrdering::Relaxed), file_count));
    });
    let (logged, file_count) = done_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("session-change callback deadlocked on re-entrant log");
    assert!(logged, "callback never ran");
    assert!(
        file_count >= 2,
        "expected a rotation, got {file_count} files"
    );
}
