use std::fs;

use brain::startup_migration::compat::RUNTIME_COMPAT_EPOCH;
use brain::startup_migration::live::{LiveGuard, LiveKind, LiveRecord, scan_live_instances};
use brain::startup_migration::pending::{
    PENDING_MIGRATION_EXIT_CODE, build_pending_record, read_installed_version,
    read_pending_migration, write_pending_migration,
};
use brain::workspace::WorkspaceId;

use super::{LiveFixture, WORKSPACE_ID, sha256_file};

fn assert_recorded_migration_version(fixture: &LiveFixture, expected: &str) {
    let recorded =
        fs::read_to_string(fixture.home.join(".config/brain/migrations/version")).unwrap();
    assert_eq!(recorded.trim(), expected);
}

fn assert_command_blocked_with_exit_75(fixture: &LiveFixture, command_args: &[&str]) {
    let blocked = fixture.run(command_args);
    let stderr = String::from_utf8_lossy(&blocked.stderr);
    assert_eq!(
        blocked.status.code(),
        Some(PENDING_MIGRATION_EXIT_CODE),
        "command={command_args:?} stderr: {stderr}"
    );
    assert!(
        stderr.contains("Restart brain"),
        "command={command_args:?} {stderr}"
    );
    assert!(
        stderr.contains("brain killall"),
        "command={command_args:?} {stderr}"
    );
}

fn register_old_tui_guard(fixture: &LiveFixture, version: &str, compat_epoch: u32) -> LiveGuard {
    LiveGuard::register_at(
        &fixture.home,
        &LiveRecord {
            schema_version: 1,
            kind: LiveKind::Tui,
            pid: std::process::id(),
            version: version.to_owned(),
            compat_epoch,
            workspace_id: Some(WorkspaceId::parse(WORKSPACE_ID).unwrap()),
            workspace_name: Some("alpha".to_owned()),
        },
    )
    .unwrap()
}

#[test]
fn same_epoch_refresh_succeeds_while_live_tui_and_server_guards_are_held() {
    let fixture = LiveFixture::new("0.113.4");
    let installed = fixture.bin_dir.join("brain");
    let installed_sha = LiveFixture::write_stub_executable(&installed, "0.113.4");
    let (staged, staged_sha) = fixture.stage_current_binary("target");

    let workspace_id = WorkspaceId::parse(WORKSPACE_ID).unwrap();
    let tui_guard = LiveGuard::register_tui(&fixture.home, workspace_id, "alpha").unwrap();
    let server_guard = LiveGuard::register_server(&fixture.home).unwrap();
    let version = env!("CARGO_PKG_VERSION");

    fixture.assert_prepare_and_preflight(&staged, version, &staged_sha, "0.113.4");
    let apply = fixture.run_refresh_apply(
        &staged,
        version,
        &staged_sha,
        "0.113.4",
        &installed,
        &installed_sha,
    );
    assert!(
        apply.status.success(),
        "apply failed: {}",
        String::from_utf8_lossy(&apply.stderr)
    );

    assert_eq!(sha256_file(&installed), staged_sha);
    assert_eq!(read_pending_migration(&fixture.home).unwrap(), None);
    let installed_meta = read_installed_version(&fixture.home)
        .unwrap()
        .expect("installed-version metadata written");
    assert_eq!(installed_meta.version, version);
    assert_eq!(installed_meta.compat_epoch, RUNTIME_COMPAT_EPOCH);
    assert_eq!(installed_meta.binary_sha256, staged_sha);

    // Live guards remained untouched throughout the live upgrade.
    assert_eq!(scan_live_instances(&fixture.home).unwrap().len(), 2);
    drop(tui_guard);
    drop(server_guard);
}

#[test]
fn pending_breaking_migration_blocks_ordinary_commands_with_exit_75_and_allows_escape_hatches() {
    let fixture = LiveFixture::new("0.113.4");
    let version = env!("CARGO_PKG_VERSION");
    write_pending_migration(
        &fixture.home,
        &build_pending_record(
            None,
            "0.113.4",
            version,
            1,
            2,
            &"a".repeat(64),
            "2026-12-09T12:00:00Z",
        ),
    )
    .unwrap();
    let old_tui = register_old_tui_guard(&fixture, "0.113.4", 1);

    assert_command_blocked_with_exit_75(&fixture, &["workspace", "list"]);
    assert_command_blocked_with_exit_75(&fixture, &["skills", "sync"]);

    // Escape hatches bypass the pending-migration gate.
    assert!(fixture.run(&["--version"]).status.success());
    assert!(fixture.run(&["server", "status"]).status.success());

    // Dropping the incompatible live guard lets the next command settle cleanly.
    drop(old_tui);
    let settled = fixture.run(&["workspace", "list"]);
    assert!(
        settled.status.success(),
        "settlement failed: {}",
        String::from_utf8_lossy(&settled.stderr)
    );
    assert_eq!(read_pending_migration(&fixture.home).unwrap(), None);
    assert_recorded_migration_version(&fixture, version);
}

#[test]
fn chained_breaking_refresh_defers_and_preserves_earliest_from_version() {
    let fixture = LiveFixture::new("0.112.0");
    let installed = fixture.bin_dir.join("brain");
    let installed_sha = LiveFixture::write_stub_executable(&installed, "0.113.4");
    let (staged, staged_sha) = fixture.stage_current_binary("target");

    write_pending_migration(
        &fixture.home,
        &build_pending_record(
            None,
            "0.112.0",
            "0.113.4",
            1,
            2,
            &installed_sha,
            "2026-12-09T10:00:00Z",
        ),
    )
    .unwrap();
    let old_tui = register_old_tui_guard(&fixture, "0.112.0", 1);
    let version = env!("CARGO_PKG_VERSION");

    fixture.assert_prepare_and_preflight(&staged, version, &staged_sha, "0.113.4");
    let apply = fixture.run_refresh_apply(
        &staged,
        version,
        &staged_sha,
        "0.113.4",
        &installed,
        &installed_sha,
    );
    let stderr = String::from_utf8_lossy(&apply.stderr);
    assert!(apply.status.success(), "deferred apply failed: {stderr}");
    assert!(stderr.contains("breaking migrations deferred"), "{stderr}");
    assert_eq!(sha256_file(&installed), staged_sha);

    let pending = read_pending_migration(&fixture.home)
        .unwrap()
        .expect("pending.json preserved");
    assert_eq!(
        (
            pending.from_version.as_str(),
            pending.to_version.as_str(),
            pending.required_epoch
        ),
        ("0.112.0", version, RUNTIME_COMPAT_EPOCH)
    );
    assert_recorded_migration_version(&fixture, "0.112.0");

    drop(old_tui);
    let settled = fixture.run(&["workspace", "list"]);
    assert!(
        settled.status.success(),
        "post-chain settlement failed: {}",
        String::from_utf8_lossy(&settled.stderr)
    );
    assert_eq!(read_pending_migration(&fixture.home).unwrap(), None);
    assert_recorded_migration_version(&fixture, version);
}

#[test]
fn an_open_0_124_tui_defers_the_ownership_migration_and_is_named() {
    let fixture = LiveFixture::new("0.124.0");
    let registry = fixture.home.join(".config/brain/env.json");
    let mut doc: serde_json::Value = serde_json::from_slice(&fs::read(&registry).unwrap()).unwrap();
    doc["schema_version"] = serde_json::json!(5);
    fs::write(registry, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    let installed = fixture.bin_dir.join("brain");
    let installed_sha = LiveFixture::write_stub_executable(&installed, "0.124.0");
    let (staged, staged_sha) = fixture.stage_current_binary("target");
    let old_tui = register_old_tui_guard(&fixture, "0.124.0", 4);
    let version = env!("CARGO_PKG_VERSION");
    let record = fixture.home.join(".cache/brain/ownership");

    fixture.assert_prepare_and_preflight(&staged, version, &staged_sha, "0.124.0");
    let apply = fixture.run_refresh_apply(
        &staged,
        version,
        &staged_sha,
        "0.124.0",
        &installed,
        &installed_sha,
    );

    let stderr = String::from_utf8_lossy(&apply.stderr);
    assert!(apply.status.success(), "deferred apply failed: {stderr}");
    assert!(stderr.contains("breaking migrations deferred"), "{stderr}");
    assert!(stderr.contains("alpha"), "the open TUI is named: {stderr}");
    assert!(!record.exists(), "nothing is written while it is open");

    let pending = read_pending_migration(&fixture.home).unwrap().unwrap();
    assert_eq!(pending.required_epoch, 5);
    assert_eq!(pending.minimum_settler_epoch, Some(5));
    assert_command_blocked_with_exit_75(&fixture, &["workspace", "list"]);
    assert_recorded_migration_version(&fixture, "0.124.0");
    assert!(!record.exists());

    drop(old_tui);
    let settled = fixture.run(&["workspace", "list"]);
    assert!(
        settled.status.success(),
        "{}",
        String::from_utf8_lossy(&settled.stderr)
    );
    assert!(record.is_dir());
}
