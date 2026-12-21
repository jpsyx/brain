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
