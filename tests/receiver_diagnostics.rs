//! End-to-end diagnostic guarantees for the three recurring receiver bugs.
//!
//! Bug (a): a receiver does not respond. Signature failures, curl transport
//! failures, and hook early exits must name an exact content-free reason.
//! Bug (b): a message is never submitted. Covered by unit tests beside the
//! TUI runtime (edge-triggered pending, artifact categories).
//! Bug (c): the queue stops. Covered by unit tests beside the durable store
//! (deduplicated blocked-state logger) and the server lifecycle.

use std::path::{Path, PathBuf};
use std::process::Command;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use brain::server::delivery::{CurlFailureClass, classify_curl_stderr};
use brain::server::security::{
    SignatureVerifyFailure, verify_resend, verify_resend_detailed, verify_twilio,
    verify_twilio_detailed,
};

const CANARY: &str = "diagnostic-canary-41f2-private";

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn now_unix() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs()
        .to_string()
}

#[test]
fn resend_verification_names_the_exact_failure_reason() {
    let key = b"test signing secret";
    let secret = format!("whsec_{}", STANDARD.encode(key));
    let body = br#"{"type":"email.received"}"#;
    let fresh = now_unix();

    // Stale timestamp is clock skew, not a signature problem.
    assert_eq!(
        verify_resend_detailed(&secret, "msg-1", "1", body, "v1,AAAA"),
        Err(SignatureVerifyFailure::ClockSkew)
    );
    // An unparseable timestamp is its own reason.
    assert_eq!(
        verify_resend_detailed(&secret, "msg-1", "soon", body, "v1,AAAA"),
        Err(SignatureVerifyFailure::InvalidTimestamp)
    );
    // A secret that is not base64 names the secret, not the signature.
    assert_eq!(
        verify_resend_detailed("whsec_!!!not-base64!!!", "msg-1", &fresh, body, "v1,AAAA"),
        Err(SignatureVerifyFailure::InvalidBase64Secret)
    );
    // A signature without the v1 encoding is malformed.
    assert_eq!(
        verify_resend_detailed(&secret, "msg-1", &fresh, body, "plain-text"),
        Err(SignatureVerifyFailure::InvalidSignatureFormat)
    );
    // Well-formed but wrong is a mismatch.
    assert_eq!(
        verify_resend_detailed(
            &secret,
            "msg-1",
            &fresh,
            body,
            "v1,AAAAAAAAAAAAAAAAAAAAAA=="
        ),
        Err(SignatureVerifyFailure::SignatureMismatch)
    );
    // The boolean wrapper agrees with the detailed result.
    assert!(!verify_resend(&secret, "msg-1", "1", body, "v1,AAAA"));
}

#[test]
fn twilio_verification_names_the_exact_failure_reason() {
    let fields = std::collections::BTreeMap::new();
    assert_eq!(
        verify_twilio_detailed("token", "https://example.test/sms", &fields, ""),
        Err(SignatureVerifyFailure::MissingHeader)
    );
    assert_eq!(
        verify_twilio_detailed("token", "https://example.test/sms", &fields, "!!!"),
        Err(SignatureVerifyFailure::InvalidSignatureFormat)
    );
    assert_eq!(
        verify_twilio_detailed(
            "token",
            "https://example.test/sms",
            &fields,
            "AAAAAAAAAAAAAAAAAAAAAAAAAAA="
        ),
        Err(SignatureVerifyFailure::SignatureMismatch)
    );
    assert!(!verify_twilio(
        "token",
        "https://example.test/sms",
        &fields,
        ""
    ));
}

#[test]
fn curl_stderr_maps_to_a_safe_transport_class_without_echoing_content() {
    assert_eq!(
        classify_curl_stderr(b"curl: (6) Could not resolve host: api.example.test"),
        CurlFailureClass::Dns
    );
    assert_eq!(
        classify_curl_stderr(b"curl: (60) SSL certificate problem: self signed"),
        CurlFailureClass::Tls
    );
    assert_eq!(
        classify_curl_stderr(b"curl: (28) Operation timed out after 30001 ms"),
        CurlFailureClass::Timeout
    );
    assert_eq!(
        classify_curl_stderr(b"curl: (7) Failed to connect: Connection refused"),
        CurlFailureClass::ConnectRefused
    );
    assert_eq!(
        classify_curl_stderr(b"curl: (56) Recv failure: Connection reset by peer"),
        CurlFailureClass::Reset
    );
    // Arbitrary private text never survives as a class label.
    let class = classify_curl_stderr(format!("curl: (2) failed {CANARY}").as_bytes());
    assert_eq!(class, CurlFailureClass::Other);
    assert!(!format!("{class:?}").contains(CANARY));
}

#[test]
fn hook_scripts_write_content_free_daily_logs_on_early_exit() {
    let home = tempfile::tempdir().expect("temp home");
    let logs_dir = home.path().join(".cache/brain/logs");
    let payload = serde_json::json!({
        "hook_event_name": "UserPromptSubmit",
        "session_id": "diag-session",
        "prompt": CANARY,
    })
    .to_string();
    for script in [
        "scripts/receiver_observation_bridge.py",
        "scripts/agent_session_start_hook.py",
        "scripts/agent_session_stop_hook.py",
    ] {
        let output = Command::new("python3")
            .arg(repo_root().join(script))
            .env("HOME", home.path())
            .env("BRAIN_WORKSPACE", "diagws")
            .env("BRAIN_RECEIVER_JOB_TOKEN", CANARY)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut child| {
                use std::io::Write as _;
                child
                    .stdin
                    .take()
                    .expect("stdin")
                    .write_all(payload.as_bytes())
                    .ok();
                child.wait_with_output()
            })
            .expect("run hook");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stdout.contains(CANARY), "{script} leaked canary to stdout");
        assert!(!stderr.contains(CANARY), "{script} leaked canary to stderr");
    }
    let daily = daily_hook_logs(&logs_dir);
    assert!(
        !daily.is_empty(),
        "hooks wrote no daily log under {}",
        logs_dir.display()
    );
    for path in &daily {
        let contents = std::fs::read_to_string(path).expect("daily hook log");
        assert!(!contents.is_empty(), "{} is empty", path.display());
        assert!(
            !contents.contains(CANARY),
            "{} leaked the private canary",
            path.display()
        );
        assert!(
            !contents.contains("BRAIN_RECEIVER_JOB_TOKEN="),
            "{} leaked the job token assignment",
            path.display()
        );
    }
}

fn daily_hook_logs(logs_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(logs_dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().contains("__hook__diagws__daily.log"))
        })
        .collect()
}
