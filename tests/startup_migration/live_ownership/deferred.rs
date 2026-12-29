use std::os::unix::fs::PermissionsExt as _;

use brain::startup_migration::live::{LiveGuard, LiveKind, LiveRecord};

fn old_tui(fixture: &Fixture) -> LiveGuard {
    LiveGuard::register_at(
        &fixture.home,
        &LiveRecord {
            schema_version: 1,
            kind: LiveKind::Tui,
            pid: std::process::id(),
            version: LAST_WITHOUT_OWNERSHIP.into(),
            compat_epoch: 4,
            workspace_id: None,
            workspace_name: Some("family".into()),
        },
    )
    .unwrap()
}

fn restrict_lock(fixture: &Fixture, guard: &LiveGuard, mode: u32) {
    let path = fixture
        .home
        .join(".cache/brain/live")
        .join(guard.lock_name());
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn direct_downgrade_also_checks_live_guards_even_without_legacy_process_files() {
    let fixture = machine_with_a_record();
    let tui = LiveGuard::register_tui(
        &fixture.home,
        brain::workspace::WorkspaceId::new(),
        "family",
    )
    .unwrap();
    let server = LiveGuard::register_server(&fixture.home).unwrap();
    for guard in [tui, server] {
        let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);
        assert!(!output.status.success());
        assert!(hooks_match(&fixture, "scripts"));
        assert_eq!(record_files(&fixture).len(), 1);
        drop(guard);
    }
    succeeded(&fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn direct_installer_handoff_cannot_cross_the_epoch_of_an_open_tui() {
    let fixture = machine_on_the_last_release();
    let _tui = old_tui(&fixture);

    let output = fixture.run(&[
        "__migrate",
        "--from-version",
        LAST_WITHOUT_OWNERSHIP,
        "--to-version",
        env!("CARGO_PKG_VERSION"),
    ]);

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("family"));
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn direct_downgrade_preserves_a_pending_upgrade_until_ordinary_startup_settles_it() {
    let fixture = machine_on_the_last_release();
    let tui = old_tui(&fixture);
    assert!(!fixture.run(&["workspace", "list"]).status.success());
    let pending = fixture.home.join(".cache/brain/migrations/pending.json");
    let marker = std::fs::read(&pending).unwrap();
    drop(tui);

    let refused = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success(), "{stderr}");
    assert!(stderr.contains("pending migrations"), "{stderr}");
    assert_eq!(std::fs::read(&pending).unwrap(), marker);
    assert!(nothing_is_left(&fixture));
    assert!(hooks_match(&fixture, FROZEN));

    succeeded(&fixture.run(&["workspace", "list"]));
    assert!(!pending.exists());
    succeeded(&fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn a_read_only_older_tui_lock_still_defers_and_names_the_workspace() {
    let fixture = machine_on_the_last_release();
    let tui = old_tui(&fixture);
    restrict_lock(&fixture, &tui, 0o400);

    let output = fixture.run(&["workspace", "list"]);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("family"), "{stderr}");
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
    drop(tui);
    succeeded(&fixture.run(&["workspace", "list"]));
    assert!(hooks_match(&fixture, "scripts"));
}

#[test]
fn a_read_only_server_lock_still_blocks_direct_rollback() {
    let fixture = machine_with_a_record();
    let server = LiveGuard::register_server(&fixture.home).unwrap();
    restrict_lock(&fixture, &server, 0o400);

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("server"), "{stderr}");
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(record_files(&fixture).len(), 1);
}

#[test]
fn unreadable_live_evidence_cannot_authorize_a_downgrade() {
    let fixture = machine_with_a_record();
    let tui = old_tui(&fixture);
    restrict_lock(&fixture, &tui, 0o000);

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    assert!(!output.status.success());
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(record_files(&fixture).len(), 1);
}

#[test]
fn a_live_directory_without_search_access_cannot_hide_a_held_lock() {
    let fixture = machine_with_a_record();
    let _server = LiveGuard::register_server(&fixture.home).unwrap();
    let directory = fixture.home.join(".cache/brain/live");
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o400)).unwrap();

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!output.status.success());
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(record_files(&fixture).len(), 1);
}
