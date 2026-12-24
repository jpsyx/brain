use std::os::unix::fs::PermissionsExt as _;

use super::{
    LaunchBundle,
    owner::{Life, OwnerRecord, SpawnState, may_reap},
    reap_stale_bundles,
};

#[test]
fn may_reap_is_strictly_conservative() {
    assert!(may_reap(false, Life::Gone, Life::Gone));
    assert!(!may_reap(true, Life::Gone, Life::Gone));
    assert!(!may_reap(false, Life::Gone, Life::Unknown));
    assert!(!may_reap(false, Life::Unknown, Life::Gone));
    assert!(!may_reap(false, Life::Live, Life::Gone));
    assert!(!may_reap(false, Life::Gone, Life::Live));
    assert!(!may_reap(false, Life::Unknown, Life::Unknown));
}

#[test]
fn two_bundles_have_distinct_private_bytes_modes_and_isolated_cleanup_without_following_links() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    let source = temp.path().join("workspace-hook.py");
    std::fs::write(&source, b"v1-verified").expect("write source");

    let b1 = LaunchBundle::create(&launches, &[("hook.py", b"v1-verified")]).expect("b1");
    let mut b2 = LaunchBundle::create(&launches, &[("hook.py", b"v1-verified")]).expect("b2");
    assert_ne!(b1.root(), b2.root());
    assert_ne!(b1.launch_nonce(), b2.launch_nonce());
    b2.mark_spawning().expect("mark spawning");
    b2.mark_spawned(Some(std::process::id())).expect("mark spawned");

    // Mutating the original source never affects private bundle copies.
    std::fs::write(&source, b"mutated").expect("mutate source");
    assert_eq!(
        std::fs::read(b1.lifecycle_dir().join("hook.py")).unwrap(),
        b"v1-verified"
    );
    assert_eq!(
        std::fs::read(b2.lifecycle_dir().join("hook.py")).unwrap(),
        b"v1-verified"
    );

    // Directory mode is 0700 and file mode is 0600.
    assert_eq!(
        std::fs::metadata(b1.root()).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::metadata(b1.lifecycle_dir())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::metadata(b1.lifecycle_dir().join("hook.py"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );

    // Inject a symlink inside b1 pointing to an external directory with a sentinel file;
    // cleanup must unlink the symlink without descending into or deleting external data!
    let external_store = temp.path().join("native-store");
    std::fs::create_dir_all(&external_store).expect("mkdir store");
    let sentinel = external_store.join("keep.txt");
    std::fs::write(&sentinel, b"do-not-delete").expect("write sentinel");
    std::os::unix::fs::symlink(&external_store, b1.root().join("claude")).expect("symlink");

    let b1_root = b1.root().to_path_buf();
    b1.cleanup_before_spawn().expect("cleanup b1");
    assert!(!b1_root.exists(), "b1 removed");
    assert!(sentinel.exists(), "external target must NEVER be deleted");
    assert!(
        b2.lifecycle_dir().join("hook.py").exists(),
        "b2 must remain live after b1 cleanup"
    );
    b2.confirm_exit_and_cleanup()
        .map_err(|boxed| boxed.1)
        .expect("cleanup b2");
}

#[test]
fn reap_stale_bundles_handles_locked_malformed_spawning_dead_child_and_live_child() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    std::fs::create_dir_all(&launches).expect("mkdir launches");

    // 1. Live locked bundle is never reaped.
    let live = LaunchBundle::create(&launches, &[("hook.py", b"live")]).expect("live");
    assert_eq!(reap_stale_bundles(&launches), 0);
    assert!(live.root().exists());

    // 2. Malformed owner.json is kept pending (Unknown).
    let malformed = launches.join("bundle-malformed");
    std::fs::create_dir_all(&malformed).expect("mkdir malformed");
    std::fs::write(malformed.join("owner.json"), b"{bad-json").expect("write malformed");
    std::fs::write(malformed.join("owner.lock"), b"").expect("write lock");

    // 3. Interrupted Spawning window is kept pending (child Unknown).
    let spawning = launches.join("bundle-spawning");
    std::fs::create_dir_all(&spawning).expect("mkdir spawning");
    let spawning_rec = OwnerRecord {
        schema_version: 1,
        launch_nonce: "n-spawning".to_owned(),
        owner_pid: 999_999_999,
        owner_start_secs: None,
        spawn: SpawnState::Spawning,
    };
    std::fs::write(
        spawning.join("owner.json"),
        serde_json::to_vec(&spawning_rec).unwrap(),
    )
    .unwrap();
    std::fs::write(spawning.join("owner.lock"), b"").unwrap();

    // 4. Dead parent with live child (current test PID) is kept pending.
    let live_child = launches.join("bundle-live-child");
    std::fs::create_dir_all(&live_child).expect("mkdir live_child");
    let live_child_rec = OwnerRecord {
        schema_version: 1,
        launch_nonce: "n-live-child".to_owned(),
        owner_pid: 999_999_999,
        owner_start_secs: None,
        spawn: SpawnState::Spawned {
            child_pid: Some(std::process::id()),
            child_start_secs: None,
        },
    };
    std::fs::write(
        live_child.join("owner.json"),
        serde_json::to_vec(&live_child_rec).unwrap(),
    )
    .unwrap();
    std::fs::write(live_child.join("owner.lock"), b"").unwrap();

    // 5. Dead parent with confirmed-gone child (or Exited) IS reaped.
    let stale = launches.join("bundle-stale-gone");
    std::fs::create_dir_all(stale.join("lifecycle")).expect("mkdir stale");
    std::fs::write(stale.join("lifecycle/hook.py"), b"old").unwrap();
    let stale_rec = OwnerRecord {
        schema_version: 1,
        launch_nonce: "n-stale".to_owned(),
        owner_pid: 999_999_999,
        owner_start_secs: None,
        spawn: SpawnState::Exited,
    };
    std::fs::write(
        stale.join("owner.json"),
        serde_json::to_vec(&stale_rec).unwrap(),
    )
    .unwrap();
    std::fs::write(stale.join("owner.lock"), b"").unwrap();

    let reaped = reap_stale_bundles(&launches);
    assert_eq!(reaped, 1, "only the confirmed-gone bundle may be reaped");
    assert!(!stale.exists(), "stale bundle should be removed");
    assert!(live.root().exists(), "live bundle stays");
    assert!(malformed.exists(), "malformed bundle stays pending");
    assert!(spawning.exists(), "spawning-window bundle stays pending");
    assert!(live_child.exists(), "dead-parent live-child bundle stays pending");

    live.cleanup_before_spawn().expect("cleanup live");
}

#[test]
fn failed_grant_revocation_retains_bundle_and_owner_lock_until_writable_retry() {
    use std::os::unix::fs::PermissionsExt as _;

    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    std::fs::create_dir_all(&launches).expect("mkdir launches");

    let mut bundle = LaunchBundle::create(&launches, &[("hook.py", b"v2")]).expect("bundle");
    let grant = super::grant::LaunchGrant::new(super::grant::LaunchGrantIdentity {
        launch_nonce: bundle.launch_nonce().to_owned(),
        generation: 1,
        role: "manual".to_owned(),
        workspace_id: "11111111-2222-4333-8444-555555555555".to_owned(),
        actor_id: "pablo".to_owned(),
        channel: "interactive".to_owned(),
        frontend: "claude".to_owned(),
        owner_lock_id: bundle.owner_lock_id().to_owned(),
    })
    .with_instance_id(Some("m1".to_owned()))
    .with_pid(Some(1234));
    bundle.write_grant(None, &grant).expect("write grant");
    let lifecycle_dir = bundle.lifecycle_dir().to_path_buf();
    let bundle_root = bundle.root().to_path_buf();

    // Make lifecycle_dir read-only so unlinking grant.json fails.
    std::fs::set_permissions(&lifecycle_dir, std::fs::Permissions::from_mode(0o500))
        .expect("chmod 0500");

    let (retained, err) = *bundle
        .confirm_exit_and_cleanup()
        .expect_err("revocation failure must fail closed and return retained bundle");
    assert!(
        err.to_string().contains("revoke launch grant"),
        "unexpected error: {err}"
    );
    assert!(bundle_root.exists(), "bundle must remain until revocation succeeds");
    // While retained, reaper MUST NOT steal the locked bundle.
    assert_eq!(reap_stale_bundles(&launches), 0);

    // Restore permissions and retry cleanup: succeeds and removes bundle.
    std::fs::set_permissions(&lifecycle_dir, std::fs::Permissions::from_mode(0o700))
        .expect("chmod 0700");
    retained
        .confirm_exit_and_cleanup()
        .map_err(|boxed| boxed.1)
        .expect("retry cleanup succeeds");
    assert!(!bundle_root.exists());
}

#[test]
fn confirm_exit_and_cleanup_refuses_unrecognized_entry_and_remains_retryable() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    std::fs::create_dir_all(&launches).expect("mkdir launches");

    // Unrecognized file directly under bundle_root must fail closed immediately,
    // and retrying cleanup after the file is removed must succeed even though
    // `lifecycle/` was already cleaned up on the first pass.
    let bundle_unrec = LaunchBundle::create(&launches, &[("hook.py", b"v1")]).expect("bundle");
    let unrec_root = bundle_unrec.root().to_path_buf();
    std::fs::write(unrec_root.join("unexpected.txt"), b"keep").expect("write unexpected");
    let (retained, err) = *bundle_unrec
        .confirm_exit_and_cleanup()
        .expect_err("unrecognized entry must fail closed");
    assert!(
        err.to_string().contains("remove launch bundle dir"),
        "unexpected error: {err}"
    );
    assert!(unrec_root.join("unexpected.txt").exists());
    std::fs::remove_file(unrec_root.join("unexpected.txt")).expect("remove unexpected");
    retained
        .confirm_exit_and_cleanup()
        .map_err(|boxed| boxed.1)
        .expect("cleanup succeeds once unexpected file removed");
    assert!(!unrec_root.exists());
}

#[test]
fn confirm_exit_and_cleanup_retries_transient_recognized_subdir_write() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    std::fs::create_dir_all(&launches).expect("mkdir launches");

    // Transient concurrent file writes inside a recognized subdir (e.g. a dying
    // child/hook finishing inside `claude/` or `lifecycle/`) must retry cleanly.
    let bundle_race = LaunchBundle::create(&launches, &[("hook.py", b"v2")]).expect("bundle");
    let race_root = bundle_race.root().to_path_buf();
    let claude_dir = race_root.join("claude");
    std::fs::create_dir_all(&claude_dir).expect("mkdir claude");
    for i in 0..120 {
        let sub = claude_dir.join(format!("d{i:03}"));
        std::fs::create_dir_all(&sub).expect("mkdir sub");
        std::fs::write(sub.join("f"), b"x").expect("write f");
    }
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let writer_barrier = std::sync::Arc::clone(&barrier);
    let writer_dir = claude_dir;
    let writer = std::thread::spawn(move || {
        writer_barrier.wait();
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(60);
        let mut seq = 0_u32;
        while std::time::Instant::now() < deadline {
            // Single-level `create_dir` only recreates `claude/` while `bundle_root`
            // still exists; once `confirm_exit_and_cleanup` removes `bundle_root`, it
            // fails with `ENOENT` instead of resurrecting the removed bundle dir.
            if std::fs::create_dir(&writer_dir).is_err() && !writer_dir.is_dir() {
                break;
            }
            let _ = std::fs::write(writer_dir.join(format!("late-{seq}.tmp")), b"y");
            seq += 1;
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    });

    barrier.wait();
    let result = bundle_race.confirm_exit_and_cleanup();
    writer.join().expect("join writer");
    result
        .map_err(|boxed| boxed.1)
        .expect("transient recognized-subdir writes must settle cleanly on retry");
    assert!(!race_root.exists(), "bundle root should be removed");
}

fn sample_grant(bundle: &LaunchBundle) -> super::grant::LaunchGrant {
    super::grant::LaunchGrant::new(super::grant::LaunchGrantIdentity {
        launch_nonce: bundle.launch_nonce().to_owned(),
        generation: super::grant::next_generation(),
        role: "manual".to_owned(),
        workspace_id: "11111111-2222-4333-8444-555555555555".to_owned(),
        actor_id: "pablo".to_owned(),
        channel: "interactive".to_owned(),
        frontend: "claude".to_owned(),
        owner_lock_id: bundle.owner_lock_id().to_owned(),
    })
    .with_instance_id(Some("m1".to_owned()))
    .with_pid(Some(std::process::id()))
}

fn init_test_state_db(path: &std::path::Path) {
    let conn = rusqlite::Connection::open(path).expect("open sqlite db");
    conn.execute_batch("CREATE TABLE IF NOT EXISTS probe (id INTEGER PRIMARY KEY);")
        .expect("init sqlite db");
}

#[test]
fn confirm_exit_and_cleanup_refuses_swapped_bundle_root_symlink_without_touching_target() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    let mut bundle = LaunchBundle::create(&launches, &[("hook.py", b"v1")]).expect("bundle");
    let grant = sample_grant(&bundle);
    bundle.write_grant(None, &grant).expect("write grant");

    let external_target = temp.path().join("external-victim");
    std::fs::create_dir_all(external_target.join("claude")).expect("mkdir external claude");
    std::fs::create_dir_all(external_target.join("lifecycle")).expect("mkdir external lifecycle");
    let ext_claude_file = external_target.join("claude/keep.txt");
    let ext_grant_file = external_target.join("lifecycle/grant.json");
    let ext_owner_file = external_target.join("owner.json");
    std::fs::write(&ext_claude_file, b"keep-claude").expect("write external claude");
    std::fs::write(&ext_grant_file, b"external-grant").expect("write external grant");
    std::fs::write(&ext_owner_file, b"external-owner").expect("write external owner");

    let root = bundle.root().to_path_buf();
    let aside = temp.path().join("aside-bundle");
    std::fs::rename(&root, &aside).expect("move bundle aside");
    std::os::unix::fs::symlink(&external_target, &root).expect("swap bundle_root with symlink");

    let result = bundle.confirm_exit_and_cleanup();
    assert!(
        result.is_err(),
        "cleanup must refuse symlink-swapped bundle_root"
    );
    assert_eq!(
        std::fs::read(&ext_grant_file).expect("external grant must remain intact"),
        b"external-grant"
    );
    assert!(
        !external_target.join("lifecycle/grant.lock").exists(),
        "grant boundary must not create grant.lock inside symlink target"
    );
    assert_eq!(
        std::fs::read(&ext_owner_file).expect("external owner must remain intact"),
        b"external-owner"
    );
    assert!(
        ext_claude_file.exists(),
        "external target files must never be removed"
    );
    assert!(
        std::fs::symlink_metadata(&root)
            .expect("symlink remains untouched")
            .file_type()
            .is_symlink()
    );
}

#[test]
fn confirm_exit_and_cleanup_refuses_replacement_bundle_root_directory() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    let bundle = LaunchBundle::create(&launches, &[("hook.py", b"v1")]).expect("bundle");
    let root = bundle.root().to_path_buf();
    let aside = temp.path().join("aside-orig");
    std::fs::rename(&root, &aside).expect("move original bundle aside");

    // Create an unrelated replacement directory at the exact same path (different dev/ino).
    std::fs::create_dir_all(root.join("claude")).expect("mkdir replacement claude");
    std::fs::create_dir_all(root.join("lifecycle")).expect("mkdir replacement lifecycle");
    let victim = root.join("claude/victim.txt");
    std::fs::write(&victim, b"do-not-delete").expect("write victim");

    let result = bundle.confirm_exit_and_cleanup();
    assert!(
        result.is_err(),
        "cleanup must fail closed when bundle_root (dev, ino) changed"
    );
    assert!(
        victim.exists(),
        "unrelated replacement tree must never be swept or deleted"
    );
}

#[test]
fn cleanup_before_spawn_refuses_replacement_bundle_root_directory() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    let bundle = LaunchBundle::create(&launches, &[("hook.py", b"v1")]).expect("bundle");
    let root = bundle.root().to_path_buf();
    let aside = temp.path().join("aside-orig-prespawn");
    std::fs::rename(&root, &aside).expect("move original bundle aside");

    std::fs::create_dir_all(root.join("claude")).expect("mkdir replacement claude");
    let victim = root.join("claude/victim.txt");
    std::fs::write(&victim, b"do-not-delete").expect("write victim");

    let result = bundle.cleanup_before_spawn();
    assert!(
        result.is_err(),
        "cleanup_before_spawn must fail closed when bundle_root (dev, ino) changed"
    );
    assert!(
        victim.exists(),
        "unrelated replacement tree must never be deleted by cleanup_before_spawn"
    );
}

#[test]
fn revoke_grant_refuses_symlinked_lifecycle_dir_for_tracked_and_untracked() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    let state_db = temp.path().join("state.db");
    init_test_state_db(&state_db);

    for db_opt in [None, Some(state_db.as_path())] {
        let mut bundle = LaunchBundle::create(&launches, &[("hook.py", b"v1")]).expect("bundle");
        let grant = sample_grant(&bundle);
        bundle.write_grant(db_opt, &grant).expect("write grant");

        let external_lifecycle = temp.path().join(if db_opt.is_some() {
            "ext-lifecycle-tracked"
        } else {
            "ext-lifecycle-untracked"
        });
        std::fs::create_dir_all(&external_lifecycle).expect("mkdir ext lifecycle");
        let ext_grant = external_lifecycle.join("grant.json");
        std::fs::write(&ext_grant, b"external-grant").expect("write ext grant");

        let lifecycle = bundle.lifecycle_dir().to_path_buf();
        let aside = temp.path().join(if db_opt.is_some() {
            "aside-lifecycle-tracked"
        } else {
            "aside-lifecycle-untracked"
        });
        std::fs::rename(&lifecycle, &aside).expect("move lifecycle aside");
        std::os::unix::fs::symlink(&external_lifecycle, &lifecycle)
            .expect("replace lifecycle with symlink");

        let err = bundle
            .revoke_grant()
            .expect_err("revoke_grant must refuse symlinked lifecycle_dir");
        assert!(
            !err.to_string().is_empty(),
            "error must report refused symlink"
        );
        assert_eq!(
            std::fs::read(&ext_grant).expect("external grant.json must remain intact"),
            b"external-grant"
        );
        assert!(
            !external_lifecycle.join("grant.lock").exists(),
            "grant.lock must not be created inside external symlink target"
        );
    }
}

#[test]
fn confirm_exit_and_cleanup_preserves_owner_files_on_unrecognized_entry_for_tracked_and_untracked_grants() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    let state_db = temp.path().join("state.db");
    init_test_state_db(&state_db);

    for db_opt in [None, Some(state_db.as_path())] {
        let mut bundle = LaunchBundle::create(&launches, &[("hook.py", b"v1")]).expect("bundle");
        let grant = sample_grant(&bundle);
        bundle.write_grant(db_opt, &grant).expect("write grant");
        let root = bundle.root().to_path_buf();
        let unexpected = root.join("unexpected.txt");
        std::fs::write(&unexpected, b"keep").expect("write unexpected");

        let (retained, err) = *bundle
            .confirm_exit_and_cleanup()
            .expect_err("unrecognized entry must fail closed");
        assert!(
            err.to_string().contains("remove launch bundle dir"),
            "unexpected error: {err}"
        );
        assert!(unexpected.exists(), "unexpected entry remains");
        assert!(
            root.join("owner.lock").exists(),
            "owner.lock must remain intact when cleanup fails closed (PROD-N1)"
        );
        assert!(
            root.join("owner.json").exists(),
            "owner.json must remain intact when cleanup fails closed (PROD-N1)"
        );
        assert_eq!(reap_stale_bundles(&launches), 0);

        std::fs::remove_file(&unexpected).expect("remove unexpected");
        retained
            .confirm_exit_and_cleanup()
            .map_err(|boxed| boxed.1)
            .expect("retry cleanup must succeed for both tracked and untracked grants");
        assert!(!root.exists(), "bundle root removed on retry");
    }
}

#[test]
fn confirm_exit_and_cleanup_converges_when_bundle_root_externally_removed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    let mut bundle = LaunchBundle::create(&launches, &[("hook.py", b"v1")]).expect("bundle");
    let grant = sample_grant(&bundle);
    bundle.write_grant(None, &grant).expect("write grant");
    std::fs::remove_dir_all(bundle.root()).expect("externally remove bundle root");

    bundle
        .confirm_exit_and_cleanup()
        .map_err(|boxed| boxed.1)
        .expect("externally removed bundle_root must converge cleanly to Ok(())");
}

#[test]
fn confirm_exit_and_cleanup_removes_fifo_inside_recognized_subdir() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    let bundle = LaunchBundle::create(&launches, &[("hook.py", b"v1")]).expect("bundle");
    let root = bundle.root().to_path_buf();
    let claude_dir = root.join("claude");
    std::fs::create_dir_all(&claude_dir).expect("mkdir claude");
    let fifo = claude_dir.join("hook.fifo");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::from_bits_truncate(0o600))
        .expect("mkfifo");

    bundle
        .confirm_exit_and_cleanup()
        .map_err(|boxed| boxed.1)
        .expect("FIFO inside recognized subdir must be removed cleanly (PROD-N2)");
    assert!(!root.exists(), "bundle root removed after FIFO cleanup");
}

/// Every preparation reaps first, so a concurrent launch's reaper may hold a new
/// bundle's `owner.lock` for a moment between its creation and its lock.
#[test]
fn creating_a_bundle_survives_a_concurrent_reaper() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    drop(LaunchBundle::create(&launches, &[]).expect("create launches directory"));

    let failures: Vec<String> = with_concurrent_reapers(&launches, || {
        (0..200)
            .filter_map(|_| match LaunchBundle::create(&launches, &[]) {
                Ok(bundle) => {
                    bundle.cleanup_before_spawn().expect("cleanup");
                    None
                }
                Err(error) => Some(error.to_string()),
            })
            .collect()
    });

    assert_eq!(failures, Vec::<String>::new());
}

#[test]
fn a_panicking_attempt_does_not_hang_on_concurrent_reapers() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    drop(LaunchBundle::create(&launches, &[]).expect("create launches directory"));
    let (outcome, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_concurrent_reapers(&launches, || -> Vec<String> { panic!("attempt failed") })
        }))
        .is_err();
        let _ = outcome.send(panicked);
    });
    let panicked = received
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("a panicking attempt must release the reapers instead of hanging the scope");
    assert!(panicked, "the attempt's panic must propagate");
}

/// Runs `body` while four threads reap `launches`. The reapers stop even when
/// `body` panics, so the scope can join them instead of hanging.
fn with_concurrent_reapers<T>(launches: &std::path::Path, body: impl FnOnce() -> T) -> T {
    use std::sync::atomic::{AtomicBool, Ordering};

    struct StopReapers<'a>(&'a AtomicBool);

    impl Drop for StopReapers<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        // Armed before the first spawn, so a failing spawn also stops the others.
        let _stop = StopReapers(&done);
        for _ in 0..4 {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    reap_stale_bundles(launches);
                }
            });
        }
        body()
    })
}
