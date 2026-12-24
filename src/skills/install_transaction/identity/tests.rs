use super::*;

#[test]
fn released_sync_lock_during_kind_observation_can_be_acquired() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let identity = InstallIdentity::sandbox_with_cache(root.path(), cache.path()).unwrap();
    let owner = identity.acquire_sync().unwrap();
    let successor = identity
        .acquire_sync_observed(|| drop(owner))
        .expect("a released ephemeral lock must not become an unreadable source");
    assert!(identity.sync_active().unwrap());
    drop(successor);
    assert!(!identity.sync_active().unwrap());
}

#[test]
fn sync_lock_observation_preserves_live_owner_and_refuses_unsafe_kinds() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let identity = InstallIdentity::sandbox_with_cache(root.path(), cache.path()).unwrap();
    let owner = identity.acquire_sync().unwrap();
    let path = identity.sync_lock();
    let bytes = fs::read(&path).unwrap();
    assert!(identity.acquire_sync().err().unwrap().is::<SyncBusy>());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    drop(owner);

    let outside = root.path().join("outside");
    fs::write(&outside, b"preserve").unwrap();
    std::os::unix::fs::symlink(&outside, &path).unwrap();
    assert!(identity.acquire_sync().is_err());
    assert!(
        fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(&outside).unwrap(), b"preserve");
    fs::remove_file(&path).unwrap();

    fs::create_dir(&path).unwrap();
    assert!(identity.acquire_sync().is_err());
    assert!(path.is_dir());
    fs::remove_dir(&path).unwrap();

    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    assert!(identity.acquire_sync().is_err());
    drop(listener);
    fs::remove_file(&path).unwrap();
    assert!(identity.acquire_sync().is_ok());
}

/// Plan unit M5.6: for a workspace on protocol 2 the identity's sync
/// questions never read the legacy lock file or journal: both are made
/// unreadable here, and every answer is still "nothing to wait for".
#[test]
fn a_v2_identity_never_reads_the_legacy_lock_or_journal() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let legacy = InstallIdentity::sandbox_with_cache(root.path(), cache.path()).unwrap();
    fs::create_dir_all(legacy.sync_lock()).unwrap();
    fs::create_dir_all(legacy.receive_journal()).unwrap();
    assert!(legacy.acquire_sync().is_err());
    assert!(legacy.receive_phase().is_err());

    let v2 = legacy.with_quiet(false);
    assert!(matches!(v2.acquire_sync().unwrap(), SyncHold::Empty));
    assert!(!v2.sync_active().unwrap());
    assert_eq!(v2.receive_phase().unwrap(), None);
    v2.clear_receive().unwrap();
    assert!(v2.sync_lock().is_dir() && v2.receive_journal().is_dir());
}

/// A subprocess spawned on another thread holds a copy of every descriptor
/// until it execs, so closing ours alone would leave the lock taken.
#[test]
fn a_released_install_lock_is_free_while_a_descriptor_copy_is_still_open() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let identity = InstallIdentity::sandbox_with_cache(root.path(), cache.path()).unwrap();
    let held = LockedInstall::acquire(&identity).unwrap();
    let inherited = held.lock.try_clone().unwrap();
    drop(held);

    LockedInstall::acquire(&identity).expect("a released lock must be free");
    drop(inherited);
}

/// A second validation that fails after the lock is taken must still free it
/// while a copy of the descriptor is open: closing our own descriptor alone
/// would keep the lock taken.
#[test]
fn a_failed_revalidation_after_locking_releases_the_install_lock() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let identity = InstallIdentity::sandbox_with_cache(root.path(), cache.path()).unwrap();
    let manifest = WorkspaceManifest::path(root.path());
    let mut inherited = None;
    let revalidated = LockedInstall::acquire_observed(&identity, |lock| {
        inherited = Some(lock.try_clone().unwrap());
        // The workspace becomes portable after the first validation, so the
        // second one refuses the sandbox identity.
        fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        fs::write(&manifest, b"{}").unwrap();
    });
    assert!(revalidated.is_err());
    fs::remove_file(&manifest).unwrap();
    LockedInstall::acquire(&identity).expect("a failed acquisition must release the install lock");
    drop(inherited);
}
