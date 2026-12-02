//! Every `Remote` implementation passes the one contract in `support/contract.rs`.

mod support;

use brain_sync::layout;
use brain_sync::remote::daemon::RcloneDaemon;
use brain_sync::remote::{PutMode, Remote, RemoteError};
use brain_sync::testing::MemoryRemote;
use support::measure::{content, done, sha256, wait_job};

#[test]
fn memory_remote() {
    let scratch = tempfile::tempdir().expect("a scratch directory");
    support::contract::check(&MemoryRemote::new(), scratch.path());
}

#[test]
fn daemon_on_a_local_directory() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let Some(daemon) = support::local_daemon(&dir.path().join("remote"), &dir.path().join("state"))
    else {
        return;
    };
    let scratch = dir.path().join("scratch");
    std::fs::create_dir_all(&scratch).expect("create the scratch directory");
    support::contract::check(&daemon, &scratch);
}

/// A crypt remote has no hash in common with a local file, so rclone's
/// `CheckSum` falls back to comparing sizes. Check 4's same-size, same-time
/// different bytes must still end as `Immutable` (found on B2 in M1.8).
#[test]
fn daemon_on_a_local_crypt_directory() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let Some(daemon) = crypt_daemon(&dir) else {
        return;
    };
    let scratch = dir.path().join("scratch");
    std::fs::create_dir_all(&scratch).expect("create the scratch directory");
    support::contract::check(&daemon, &scratch);
}

/// Contract 5.7: an object's key is its content's SHA-256, so a put that finds
/// the object already stored ends `Done` without reading it back. On a crypt
/// remote the job transfers nothing, and the copy used to be downloaded and
/// compared, which read a large blob in full for every re-put.
#[test]
fn an_existing_object_is_not_read_back_on_crypt() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let Some(daemon) = crypt_daemon(&dir) else {
        return;
    };
    let bytes = content("an existing object", 64 * 1024);
    let key = layout::object(&sha256(&bytes));
    let src = dir.path().join("object");
    std::fs::write(&src, &bytes).expect("write the object");

    done(
        &daemon,
        daemon.start_put(&src, &key, PutMode::Immutable),
        "the first put",
    );
    let before = daemon.remote_counts().downloads;
    done(
        &daemon,
        daemon.start_put(&src, &key, PutMode::Immutable),
        "a put of the existing object",
    );
    assert_eq!(
        daemon.remote_counts().downloads,
        before,
        "the existing object was read back"
    );
}

/// What a content-addressed key still gets: rclone sees a stored object of
/// another size and refuses it, so no byte comparison is needed to catch it.
#[test]
fn a_different_object_of_another_size_is_still_refused_on_crypt() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let Some(daemon) = crypt_daemon(&dir) else {
        return;
    };
    let stored = content("an existing object", 64 * 1024);
    let other = content("another object", 64 * 1024 + 1);
    let key = layout::object(&sha256(&stored));
    let (first, second) = (dir.path().join("first"), dir.path().join("second"));
    std::fs::write(&first, &stored).expect("write the object");
    std::fs::write(&second, &other).expect("write the other object");

    done(
        &daemon,
        daemon.start_put(&first, &key, PutMode::Immutable),
        "the first put",
    );
    let refused = wait_job(&daemon, daemon.start_put(&second, &key, PutMode::Immutable));
    assert!(
        matches!(refused, Err(RemoteError::Immutable(_))),
        "different bytes under an object key must be refused, got {refused:?}"
    );
}

/// A crypt daemon whose remote and state live under `dir`, or `None` without
/// rclone.
fn crypt_daemon(dir: &tempfile::TempDir) -> Option<RcloneDaemon> {
    support::local_crypt_daemon(&dir.path().join("remote"), &dir.path().join("state"))
}
