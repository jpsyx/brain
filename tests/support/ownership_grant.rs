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
               ('test-tui', ?1, 'test', '0', 4242, NULL, 'lock', 1)",
            [workspace],
        )
        .unwrap();
    connection
        .execute(
            "INSERT OR IGNORE INTO launches VALUES
               (?1, 'test-tui', ?3, NULL, 'Test', 'main', ?2, NULL, 'running', NULL, NULL, 1, 1, 1)",
            [
                grant["launch_nonce"].as_str().unwrap(),
                grant["frontend"].as_str().unwrap(),
                workspace,
            ],
        )
        .unwrap();
    grant["schema_version"] = 2.into();
    grant["tui_id"] = "test-tui".into();
    grant["ownership_db"] = file.path.display().to_string().into();
    grant["ownership_id"] = file.identity.into();
}
