use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::time::{Duration, Instant};

use super::{
    LaunchFailureCategory, READINESS_TIMEOUT, ReadinessState, ReadinessTracker,
    classify_launch_failure, is_readiness_expired,
};
use crate::agent::AgentKind;

fn private_dir(tmp: &tempfile::TempDir) -> std::path::PathBuf {
    let dir = tmp.path().join("lifecycle");
    std::fs::create_dir_all(&dir).expect("create dir");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).expect("chmod 0700");
    dir
}

#[test]
fn readiness_expires_at_exact_90s_and_never_expires_once_ready() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = private_dir(&tmp);
    let started = Instant::now();
    let mut tracker = ReadinessTracker::new(started, AgentKind::OpenCode, dir.clone());

    assert_eq!(
        tracker.poll(started + Duration::from_millis(89_999), true),
        ReadinessState::Pending
    );
    assert_eq!(
        tracker.poll(started + READINESS_TIMEOUT, true),
        ReadinessState::TimedOut
    );
    assert!(!tracker.is_ready());

    // Valid marker transitions to Ready and never times out an idle manual turn at 600s.
    let marker = dir.join("ready");
    std::fs::write(&marker, "opencode\n").expect("write marker");
    std::fs::set_permissions(&marker, std::fs::Permissions::from_mode(0o600)).expect("chmod 0600");

    let mut tracker2 = ReadinessTracker::new(started, AgentKind::OpenCode, dir);
    assert_eq!(
        tracker2.poll(started + Duration::from_secs(1), true),
        ReadinessState::Ready
    );
    assert!(tracker2.is_ready());
    assert!(!is_readiness_expired(
        started,
        started + Duration::from_secs(600),
        true
    ));
    assert_eq!(
        tracker2.poll(started + Duration::from_secs(600), true),
        ReadinessState::Ready
    );
}

#[test]
fn readiness_rejects_symlinks_wrong_perms_foreign_content_and_detects_early_exit() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = private_dir(&tmp);
    let started = Instant::now();

    // Symlink marker rejected.
    let outside = tmp.path().join("outside");
    std::fs::write(&outside, "claude\n").expect("write outside");
    symlink(&outside, dir.join("ready")).expect("symlink");
    let mut tracker = ReadinessTracker::new(started, AgentKind::Claude, dir.clone());
    assert_eq!(
        tracker.poll(started + Duration::from_secs(1), true),
        ReadinessState::Pending
    );
    std::fs::remove_file(dir.join("ready")).expect("remove symlink");

    // World-readable marker rejected.
    std::fs::write(dir.join("ready"), "claude\n").expect("write marker");
    std::fs::set_permissions(dir.join("ready"), std::fs::Permissions::from_mode(0o644))
        .expect("chmod 0644");
    assert_eq!(
        tracker.poll(started + Duration::from_secs(1), true),
        ReadinessState::Pending
    );

    // Wrong frontend tag rejected.
    std::fs::write(dir.join("ready"), "codex\n").expect("write wrong tag");
    std::fs::set_permissions(dir.join("ready"), std::fs::Permissions::from_mode(0o600))
        .expect("chmod 0600");
    assert_eq!(
        tracker.poll(started + Duration::from_secs(1), true),
        ReadinessState::Pending
    );

    // Child exit before ready reports ExitedBeforeReady.
    assert_eq!(
        tracker.poll(started + Duration::from_secs(2), false),
        ReadinessState::ExitedBeforeReady
    );
}

#[test]
fn failure_classification_maps_closed_categories_without_echoing_canaries() {
    let canary = "SECRET_CANARY_TOKEN_999";
    let cases = [
        (
            format!("pi is not configured: no credentials ({canary})"),
            LaunchFailureCategory::MissingAuth,
        ),
        (
            format!("Codex is incompatible: version 0.1.0 ({canary})"),
            LaunchFailureCategory::UnsupportedVersion,
        ),
        (
            format!("hook script bytes changed ({canary})"),
            LaunchFailureCategory::ChangedBytes,
        ),
        (
            format!("OpenCode plugin timed_out ({canary})"),
            LaunchFailureCategory::DependencyStartup,
        ),
        (
            format!("preflight refused untrusted layer ({canary})"),
            LaunchFailureCategory::PolicyRefused,
        ),
        (
            format!("ready event absent ({canary})"),
            LaunchFailureCategory::AbsentEvent,
        ),
    ];
    for (msg, expected) in cases {
        let cat = classify_launch_failure(&msg);
        assert_eq!(cat, expected);
        assert!(!cat.code().contains(canary));
        assert!(!cat.remedy().contains(canary));
    }
}
