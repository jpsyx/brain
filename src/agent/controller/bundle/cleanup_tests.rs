use std::os::unix::fs::PermissionsExt as _;

use nix::{fcntl::open, sys::stat::Mode};

use super::{
    LaunchBundle,
    cleanup::{CleanupHooks, remove_bundle_safely_at_with_hooks},
    fd::{OwnedFd, dir_flags},
    owner::{OwnerRecord, SpawnState},
    reap_stale_bundles,
};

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

#[test]
fn remove_bundle_safely_refuses_bundle_root_swapped_to_symlink_between_retries() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    let bundle = LaunchBundle::create(&launches, &[("hook.py", b"v1")]).expect("bundle");
    let root = bundle.root().to_path_buf();
    let bundle_id = bundle.bundle_id();
    let bundle_name = root.file_name().expect("bundle name").to_os_string();

    // Make `claude/` read-only so Attempt 0 cannot remove its child and enters retry.
    let claude = root.join("claude");
    std::fs::create_dir_all(&claude).expect("mkdir claude");
    std::fs::write(claude.join("busy.tmp"), b"x").expect("write busy");
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o500)).expect("chmod 0500");

    let external_target = temp.path().join("external-mid-retry-symlink");
    std::fs::create_dir_all(external_target.join("claude")).expect("mkdir external claude");
    let ext_keep = external_target.join("claude/keep.txt");
    let ext_owner = external_target.join("owner.json");
    std::fs::write(&ext_keep, b"external-data").expect("write external keep");
    std::fs::write(&ext_owner, b"external-owner").expect("write external owner");

    let launches_fd = OwnedFd::from_raw(
        open(&launches, dir_flags(), Mode::empty()).expect("open launches fd"),
    );
    let aside = temp.path().join("aside-mid-retry-symlink");
    let mut swapped = false;
    let mut on_retry = |attempt: usize| {
        if attempt == 0 && !swapped {
            swapped = true;
            std::fs::rename(&root, &aside).expect("move bundle aside during retry sleep");
            std::os::unix::fs::symlink(&external_target, &root)
                .expect("replace bundle_root with symlink during retry sleep");
        }
    };
    let mut hooks = CleanupHooks {
        on_retry_sleep: Some(&mut on_retry),
        before_subdir_open: None,
    };

    let err = remove_bundle_safely_at_with_hooks(
        launches_fd.raw(),
        &bundle_name,
        bundle_id,
        &mut hooks,
    )
    .expect_err("Attempt 1 must refuse symlink-swapped bundle_root");
    assert!(swapped, "retry hook must have fired after Attempt 0");
    assert!(
        err.to_string().contains("symlinked"),
        "unexpected error: {err}"
    );
    assert!(ext_keep.exists(), "external target files must never be swept");
    assert_eq!(
        std::fs::read(&ext_owner).expect("external owner intact"),
        b"external-owner"
    );

    // Restore permissions on aside copy so tempdir cleanup succeeds.
    let _ = std::fs::set_permissions(
        aside.join("claude"),
        std::fs::Permissions::from_mode(0o700),
    );
}

#[test]
fn remove_bundle_safely_refuses_replacement_bundle_root_between_retries() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    let bundle = LaunchBundle::create(&launches, &[("hook.py", b"v1")]).expect("bundle");
    let root = bundle.root().to_path_buf();
    let bundle_id = bundle.bundle_id();
    let bundle_name = root.file_name().expect("bundle name").to_os_string();

    let claude = root.join("claude");
    std::fs::create_dir_all(&claude).expect("mkdir claude");
    std::fs::write(claude.join("busy.tmp"), b"x").expect("write busy");
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o500)).expect("chmod 0500");

    let launches_fd = OwnedFd::from_raw(
        open(&launches, dir_flags(), Mode::empty()).expect("open launches fd"),
    );
    let aside = temp.path().join("aside-mid-retry-replace");
    let mut swapped = false;
    let mut on_retry = |attempt: usize| {
        if attempt == 0 && !swapped {
            swapped = true;
            std::fs::rename(&root, &aside).expect("move bundle aside during retry sleep");
            std::fs::create_dir_all(root.join("claude")).expect("create replacement claude");
            std::fs::write(root.join("claude/victim.txt"), b"keep").expect("write victim");
        }
    };
    let mut hooks = CleanupHooks {
        on_retry_sleep: Some(&mut on_retry),
        before_subdir_open: None,
    };

    let err = remove_bundle_safely_at_with_hooks(
        launches_fd.raw(),
        &bundle_name,
        bundle_id,
        &mut hooks,
    )
    .expect_err("Attempt 1 must refuse replacement bundle_root with different (dev, ino)");
    assert!(swapped, "retry hook must have fired after Attempt 0");
    assert!(
        err.to_string().contains("identity changed"),
        "unexpected error: {err}"
    );
    assert!(
        root.join("claude/victim.txt").exists(),
        "replacement directory contents must remain untouched"
    );

    let _ = std::fs::set_permissions(
        aside.join("claude"),
        std::fs::Permissions::from_mode(0o700),
    );
}

#[test]
fn remove_bundle_safely_refuses_subdir_swapped_to_symlink_before_open() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    let bundle = LaunchBundle::create(&launches, &[("hook.py", b"v1")]).expect("bundle");
    let root = bundle.root().to_path_buf();
    let bundle_id = bundle.bundle_id();
    let bundle_name = root.file_name().expect("bundle name").to_os_string();

    let claude = root.join("claude");
    std::fs::create_dir_all(&claude).expect("mkdir claude");

    let external_target = temp.path().join("external-subdir-target");
    std::fs::create_dir_all(&external_target).expect("mkdir external target");
    let ext_keep = external_target.join("keep.txt");
    std::fs::write(&ext_keep, b"never-delete").expect("write keep");

    let launches_fd = OwnedFd::from_raw(
        open(&launches, dir_flags(), Mode::empty()).expect("open launches fd"),
    );
    let mut swapped = false;
    let mut before_open = |name: &std::ffi::OsStr| {
        if name == std::ffi::OsStr::new("claude") && !swapped {
            swapped = true;
            std::fs::remove_dir(&claude).expect("remove real claude dir");
            std::os::unix::fs::symlink(&external_target, &claude)
                .expect("swap claude dir with symlink right before openat");
        }
    };
    let mut hooks = CleanupHooks {
        on_retry_sleep: None,
        before_subdir_open: Some(&mut before_open),
    };

    remove_bundle_safely_at_with_hooks(
        launches_fd.raw(),
        &bundle_name,
        bundle_id,
        &mut hooks,
    )
    .expect("Dir::openat(O_NOFOLLOW) unlinks swapped subdir symlink safely without descending");
    assert!(swapped, "subdir hook must have fired");
    assert!(!root.exists(), "bundle root removed");
    assert!(
        ext_keep.exists(),
        "external symlink target must NEVER be traversed or deleted"
    );
}

#[test]
fn confirm_exit_and_cleanup_unlinks_nested_symlink_without_traversing_target() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    let bundle = LaunchBundle::create(&launches, &[("hook.py", b"v1")]).expect("bundle");
    let root = bundle.root().to_path_buf();

    let external_target = temp.path().join("external-nested-target");
    std::fs::create_dir_all(&external_target).expect("mkdir external");
    let keep = external_target.join("keep.txt");
    std::fs::write(&keep, b"safe").expect("write keep");

    let nested = root.join("claude/sub/deeper");
    std::fs::create_dir_all(&nested).expect("mkdir nested");
    std::os::unix::fs::symlink(&external_target, nested.join("escape")).expect("nested symlink");

    bundle
        .confirm_exit_and_cleanup()
        .map_err(|boxed| boxed.1)
        .expect("cleanup must remove bundle with nested symlink");
    assert!(!root.exists());
    assert!(keep.exists(), "nested symlink target must remain intact");
}

#[test]
fn confirm_exit_and_cleanup_retry_exhaustion_preserves_owner_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    let bundle = LaunchBundle::create(&launches, &[("hook.py", b"v1")]).expect("bundle");
    let root = bundle.root().to_path_buf();
    let claude = root.join("claude");
    std::fs::create_dir_all(&claude).expect("mkdir claude");
    std::fs::write(claude.join("stuck.tmp"), b"x").expect("write stuck");
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o500)).expect("chmod 0500");

    let (retained, err) = *bundle
        .confirm_exit_and_cleanup()
        .expect_err("persistent non-empty subdir must exhaust retries and fail closed");
    assert!(
        err.to_string().contains("retries exhausted"),
        "unexpected error: {err}"
    );
    assert!(
        root.join("owner.lock").exists(),
        "owner.lock must remain intact after retry exhaustion (PROD-N1)"
    );
    assert!(
        root.join("owner.json").exists(),
        "owner.json must remain intact after retry exhaustion (PROD-N1)"
    );

    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o700)).expect("chmod 0700");
    retained
        .confirm_exit_and_cleanup()
        .map_err(|boxed| boxed.1)
        .expect("retry succeeds once subdir becomes writable");
    assert!(!root.exists());
}

#[test]
fn reap_stale_bundles_ignores_symlinked_bundle_and_symlinked_owner_lock() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");
    std::fs::create_dir_all(&launches).expect("mkdir launches");

    // 1. Symlinked bundle directory pointing at an external dir with stale owner files.
    let external = temp.path().join("external-stale");
    std::fs::create_dir_all(external.join("claude")).expect("mkdir external");
    let ext_keep = external.join("claude/keep.txt");
    std::fs::write(&ext_keep, b"keep").expect("write keep");
    let stale_rec = OwnerRecord {
        schema_version: 1,
        launch_nonce: "n-ext".to_owned(),
        owner_pid: 999_999_999,
        owner_start_secs: None,
        spawn: SpawnState::Exited,
    };
    std::fs::write(
        external.join("owner.json"),
        serde_json::to_vec(&stale_rec).expect("serialize"),
    )
    .expect("write owner.json");
    std::fs::write(external.join("owner.lock"), b"").expect("write owner.lock");
    std::os::unix::fs::symlink(&external, launches.join("bundle-symlink")).expect("symlink bundle");

    // 2. Real bundle dir whose `owner.lock` is a symlink.
    let sym_lock_dir = launches.join("bundle-symlink-lock");
    std::fs::create_dir_all(&sym_lock_dir).expect("mkdir sym_lock_dir");
    let ext_lock = temp.path().join("ext.lock");
    std::fs::write(&ext_lock, b"").expect("write ext lock");
    std::os::unix::fs::symlink(&ext_lock, sym_lock_dir.join("owner.lock")).expect("symlink lock");
    std::fs::write(
        sym_lock_dir.join("owner.json"),
        serde_json::to_vec(&stale_rec).expect("serialize"),
    )
    .expect("write owner.json");

    assert_eq!(reap_stale_bundles(&launches), 0);
    assert!(ext_keep.exists(), "external target must never be reaped");
    assert!(
        sym_lock_dir.exists(),
        "bundle with symlinked owner.lock must not be reaped"
    );
}

#[test]
fn grant_boundary_rejects_symlinked_lifecycle_on_write_and_untrusted_grant_lock() {
    let temp = tempfile::tempdir().expect("tempdir");
    let launches = temp.path().join("launches");

    // 1. Swapping lifecycle_dir to a symlink before write_grant fails closed.
    let mut b1 = LaunchBundle::create(&launches, &[("hook.py", b"v1")]).expect("b1");
    let external = temp.path().join("ext-lifecycle-write");
    std::fs::create_dir_all(&external).expect("mkdir ext");
    let aside = temp.path().join("aside-lc");
    std::fs::rename(b1.lifecycle_dir(), &aside).expect("move lifecycle aside");
    std::os::unix::fs::symlink(&external, b1.lifecycle_dir()).expect("symlink lifecycle");
    let g1 = sample_grant(&b1);
    assert!(
        b1.write_grant(None, &g1).is_err(),
        "write_grant must refuse symlinked lifecycle_dir"
    );
    assert!(!external.join("grant.json").exists());
    assert!(!external.join("grant.lock").exists());

    // 2. Group/world-accessible grant.lock is refused by fstat check in grant boundary.
    let mut b2 = LaunchBundle::create(&launches, &[("hook.py", b"v2")]).expect("b2");
    let bad_lock = b2.lifecycle_dir().join("grant.lock");
    std::fs::write(&bad_lock, b"").expect("create bad lock");
    std::fs::set_permissions(&bad_lock, std::fs::Permissions::from_mode(0o644))
        .expect("chmod 0644");
    let g2 = sample_grant(&b2);
    let err = b2
        .write_grant(None, &g2)
        .expect_err("group/world-readable grant.lock must be refused");
    assert!(
        err.to_string().contains("untrusted untracked grant lock"),
        "unexpected error: {err}"
    );
    b2.cleanup_before_spawn().expect("cleanup b2");
}
