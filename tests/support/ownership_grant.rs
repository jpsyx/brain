/// Rust and the hooks read a TUI only under a UUID.
const TEST_TUI: &str = "7f3a5c21-0000-4000-8000-000000000001";

/// Give a hand-written grant the same exact ownership record as a real launch.
pub(crate) fn own_grant(lifecycle: &std::path::Path, grant: &mut serde_json::Value) {
    use std::os::unix::fs::PermissionsExt as _;

    let home = lifecycle.parent().unwrap().join("ownership-home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    let record = Record::open(&home, "test-boot").unwrap();
    let file = record.file.clone();
    drop(record);
    let connection = rusqlite::Connection::open(&file.path).unwrap();
    let workspace = grant["workspace_id"].as_str().unwrap();
    connection
        .execute(
            "INSERT OR IGNORE INTO tuis VALUES
               (?2, ?1, 'test', '0', 4242, NULL, 'lock', 1)",
            [workspace, TEST_TUI],
        )
        .unwrap();
    connection
        .execute(
            "INSERT OR IGNORE INTO launches VALUES
               (?1, ?4, ?3, NULL, 'Test', 'main', ?2, NULL, 'running', NULL, NULL, 1, 1, 1)",
            [
                grant["launch_nonce"].as_str().unwrap(),
                grant["frontend"].as_str().unwrap(),
                workspace,
                TEST_TUI,
            ],
        )
        .unwrap();
    grant["schema_version"] = 2.into();
    grant["tui_id"] = TEST_TUI.into();
    grant["ownership_db"] = file.path.display().to_string().into();
    grant["ownership_id"] = file.identity.into();
}
