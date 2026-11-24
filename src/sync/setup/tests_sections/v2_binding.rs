#[test]
fn the_sync_block_keeps_unknown_and_tuning_keys() {
    let existing = serde_json::json!({
        "enabled": false,
        "b2_bucket": "old-bucket",
        "b2_path": "prefix",
        "b2_key_id": "old-id",
        "b2_app_key": "old-key",
        "crypt_password": "obscured-pass",
        "watch": false,
        "max_delete_percent": 10,
        "exclude": ["**/big/**"],
        "max_size": "1G",
        "debounce_ms": 500,
        "protocol": 2,
        "v2_path": "store",
        "a_future_key": {"kept": true},
    });

    let block = sync_block("bucket", "key-id", "app-key", &existing);

    assert_eq!(block["enabled"], true);
    assert_eq!(block["b2_bucket"], "bucket");
    assert_eq!(block["b2_key_id"], "key-id");
    assert_eq!(block["b2_app_key"], "app-key");
    assert_eq!(block["b2_path"], "prefix");
    assert_eq!(block["crypt_password"], "obscured-pass");
    assert_eq!(block["crypt_password2"], "");
    assert_eq!(block["crypt_filename_encryption"], "");
    assert_eq!(block["crypt_directory_name_encryption"], true);
    assert_eq!(block["watch"], false);
    assert_eq!(block["max_delete_percent"], 10);
    assert_eq!(block["exclude"], serde_json::json!(["**/big/**"]));
    assert_eq!(block["max_size"], "1G");
    assert_eq!(block["debounce_ms"], 500);
    assert_eq!(block["protocol"], 2);
    assert_eq!(block["v2_path"], "store");
    assert_eq!(block["a_future_key"], serde_json::json!({"kept": true}));
}

#[test]
fn setup_binds_the_block_to_protocol_2_with_the_default_store() {
    let mut block = sync_block("bucket", "id", "key", &serde_json::json!({}));

    bind_v2(&mut block);

    assert_eq!(block["protocol"], 2);
    assert_eq!(block["v2_path"], "brain-sync-v2");
    assert_eq!(block["exclude"], serde_json::json!(["/brain-sync-v2/**"]));
    let config: SyncConfig = serde_json::from_value(block).expect("a sync block");
    assert_eq!(
        crate::sync::v2::Protocol::of(&config),
        crate::sync::v2::Protocol::V2
    );
}

#[test]
fn binding_keeps_a_chosen_store_and_excludes_it_once() {
    let mut block = sync_block(
        "bucket",
        "id",
        "key",
        &serde_json::json!({
            "protocol": 1,
            "v2_path": "store",
            "exclude": ["**/big/**", "/store/**"],
        }),
    );

    bind_v2(&mut block);
    bind_v2(&mut block);

    assert_eq!(block["protocol"], 2);
    assert_eq!(block["v2_path"], "store");
    assert_eq!(
        block["exclude"],
        serde_json::json!(["**/big/**", "/store/**"])
    );
}
