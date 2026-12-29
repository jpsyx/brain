use std::fs;

use brain::startup_migration::live::LiveGuard;
use brain::startup_migration::pending::{
    InstalledVersion, METADATA_SCHEMA_VERSION, build_pending_record, installed_version_path,
    pending_migration_path, write_installed_version, write_pending_migration,
};
use brain::workspace::WorkspaceId;

use super::{LiveFixture, WORKSPACE_ID};

#[test]
fn downgrade_refuses_while_live_tui_guard_is_held() {
    let fixture = LiveFixture::new(env!("CARGO_PKG_VERSION"));
    let target = fixture.stage_dir.join("old-brain");
    let target_sha = LiveFixture::write_stub_executable(&target, "0.101.0");
    let workspace_id = WorkspaceId::parse(WORKSPACE_ID).unwrap();
    let tui_guard = LiveGuard::register_tui(&fixture.home, workspace_id, "alpha").unwrap();

    let blocked = fixture.run_refresh_phase(
        &target,
        "0.101.0",
        "preflight",
        &target_sha,
        env!("CARGO_PKG_VERSION"),
    );
    assert!(!blocked.status.success());
    drop(tui_guard);
}

#[test]
fn downgrade_refuses_while_pending_migration_is_unsettled() {
    let fixture = LiveFixture::new(env!("CARGO_PKG_VERSION"));
    let target = fixture.stage_dir.join("old-brain");
    let target_sha = LiveFixture::write_stub_executable(&target, "0.101.0");
    write_pending_migration(
        &fixture.home,
        &build_pending_record(
            None,
            "0.113.4",
            env!("CARGO_PKG_VERSION"),
            1,
            2,
            &"b".repeat(64),
            "2026-12-09T10:00:00Z",
        ),
    )
    .unwrap();

    let blocked = fixture.run_refresh_phase(
        &target,
        "0.101.0",
        "preflight",
        &target_sha,
        env!("CARGO_PKG_VERSION"),
    );
    let stderr = String::from_utf8_lossy(&blocked.stderr);
    assert!(!blocked.status.success());
    assert!(stderr.contains("pending migrations"), "{stderr}");
}

#[test]
fn downgrade_migration_cleans_up_live_update_state() {
    let fixture = LiveFixture::new(env!("CARGO_PKG_VERSION"));
    let live_directory = fixture.home.join(".cache/brain/live");
    fs::create_dir_all(&live_directory).unwrap();
    write_installed_version(
        &fixture.home,
        &InstalledVersion {
            schema_version: METADATA_SCHEMA_VERSION,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            compat_epoch: 1,
            binary_sha256: "a".repeat(64),
        },
    )
    .unwrap();
    write_pending_migration(
        &fixture.home,
        &build_pending_record(
            None,
            "0.119.14",
            env!("CARGO_PKG_VERSION"),
            1,
            2,
            &"a".repeat(64),
            "2026-12-09T10:00:00Z",
        ),
    )
    .unwrap();

    let downgrade = [
        "__migrate",
        "--from-version",
        env!("CARGO_PKG_VERSION"),
        "--to-version",
        "0.119.14",
    ];
    let marker = pending_migration_path(&fixture.home);
    let original = fs::read(&marker).unwrap();
    let blocked = fixture.run(&downgrade);
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("pending migrations"));
    assert_eq!(fs::read(&marker).unwrap(), original);
    assert!(installed_version_path(&fixture.home).exists());
    assert!(live_directory.exists());

    let settled = fixture.run(&["workspace", "list"]);
    assert!(
        settled.status.success(),
        "{}",
        String::from_utf8_lossy(&settled.stderr)
    );
    assert!(!marker.exists());
    let output = fixture.run(&downgrade);
    assert!(
        output.status.success(),
        "downgrade migration failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!live_directory.exists());
    assert!(!fixture.home.join(".cache/brain/startup.lock").exists());
    assert!(!installed_version_path(&fixture.home).exists());
    assert!(!pending_migration_path(&fixture.home).exists());
}
