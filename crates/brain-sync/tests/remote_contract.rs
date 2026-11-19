//! Every `Remote` implementation passes the one contract in `support/contract.rs`.

mod support;

use brain_sync::testing::MemoryRemote;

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
    let Some(daemon) =
        support::local_crypt_daemon(&dir.path().join("remote"), &dir.path().join("state"))
    else {
        return;
    };
    let scratch = dir.path().join("scratch");
    std::fs::create_dir_all(&scratch).expect("create the scratch directory");
    support::contract::check(&daemon, &scratch);
}
