// `down` (plan unit M6.1): the saved legacy workspace manifest goes back
// to the remote, and the binding is removed.

#[test]
fn down_removes_the_binding_and_keeps_the_v2_state() {
    let machine = Machine::new(&[(
        "north",
        NORTH,
        Some(complete(BUCKET, &json!({"debounce_ms": 200}))),
    )]);
    assert_ok(&machine.upgrade(), "the upgrade");
    std::fs::create_dir_all(machine.state("north")).expect("the state directory");
    std::fs::write(machine.state("north").join("ledger.db"), b"kept").expect("a state file");

    let output = machine.downgrade(&[]);

    assert_ok(&output, "the downgrade");
    let north = machine.sync("north");
    assert!(north.get("protocol").is_none(), "{north}");
    assert!(north.get("v2_path").is_none(), "{north}");
    assert_eq!(north["exclude"], json!([STORE_EXCLUDE]));
    assert_eq!(north["debounce_ms"], 200);
    assert_eq!(
        std::fs::read(machine.state("north").join("ledger.db")).expect("the state file"),
        b"kept"
    );
}

#[test]
fn down_restores_the_saved_manifest() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    let original = manifest(NORTH, "0.105.0");
    machine.put("fixture/brain-sync-v2/legacy-manifest.json", &original);
    machine.put(
        "fixture/.config/workspace.json",
        &manifest(NORTH, env!("CARGO_PKG_VERSION")),
    );

    let output = machine.downgrade(&[]);

    assert_ok(&output, "the downgrade");
    assert_eq!(machine.get("fixture/.config/workspace.json"), original);
    assert_eq!(
        machine.get("fixture/brain-sync-v2/legacy-manifest.json"),
        original,
        "the store's copy is kept"
    );
    let calls = machine.calls();
    assert!(
        calls.iter().any(|call| call.starts_with("copyto ")
            && call.contains("BRAIN:fixture/.config/workspace.json")),
        "{calls:?}"
    );
    assert!(machine.sync("north").get("protocol").is_none());
}

#[test]
fn down_makes_no_remote_write_when_nothing_was_saved() {
    let machine = Machine::new(&[
        ("north", NORTH, Some(complete("no-store", &json!({})))),
        ("south", SOUTH, Some(complete("empty-store", &json!({})))),
    ]);
    assert_ok(&machine.upgrade(), "the upgrade");
    machine.put("empty-store/brain-sync-v2/format.json", b"{}");
    machine.put(
        "no-store/.config/workspace.json",
        &manifest(NORTH, "0.105.0"),
    );

    let output = machine.downgrade(&[]);

    assert_ok(&output, "the downgrade");
    let calls = machine.calls();
    assert!(!calls.is_empty(), "the remote was read");
    for call in &calls {
        assert!(
            call.starts_with("cat ") || call.starts_with("lsf "),
            "a remote write: {call}"
        );
    }
    assert!(machine.sync("north").get("protocol").is_none());
    assert!(machine.sync("south").get("protocol").is_none());
}

#[test]
fn down_makes_no_remote_write_when_the_manifest_is_already_restored() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    let original = manifest(NORTH, "0.105.0");
    machine.put("fixture/brain-sync-v2/legacy-manifest.json", &original);
    machine.put("fixture/.config/workspace.json", &original);

    assert_ok(&machine.downgrade(&[]), "the downgrade");

    let calls = machine.calls();
    assert!(
        calls.iter().any(|call| call.starts_with("cat ")
            && call.contains("BRAIN:fixture/.config/workspace.json")),
        "the remote manifest was compared: {calls:?}"
    );
    assert!(
        calls.iter().all(|call| !call.starts_with("copyto ")),
        "{calls:?}"
    );
    assert!(machine.sync("north").get("protocol").is_none());
}

#[test]
fn down_restores_the_manifest_of_a_disabled_workspace() {
    let machine = Machine::new(&[(
        "north",
        NORTH,
        Some(bound(BUCKET, &json!({"enabled": false}))),
    )]);
    let original = manifest(NORTH, "0.105.0");
    machine.put("fixture/brain-sync-v2/legacy-manifest.json", &original);
    machine.put(
        "fixture/.config/workspace.json",
        &manifest(NORTH, env!("CARGO_PKG_VERSION")),
    );

    assert_ok(&machine.downgrade(&[]), "the downgrade");

    assert_eq!(machine.get("fixture/.config/workspace.json"), original);
    let north = machine.sync("north");
    assert!(north.get("protocol").is_none(), "{north}");
    assert_eq!(north["enabled"], false);
}

#[test]
fn down_restores_the_copy_kept_in_the_state_directory() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    let original = manifest(NORTH, "0.105.0");
    std::fs::create_dir_all(machine.state("north")).expect("the state directory");
    std::fs::write(
        machine.state("north").join("legacy-manifest.json"),
        &original,
    )
    .expect("the kept copy");
    machine.put("fixture/brain-sync-v2/format.json", b"{}");
    machine.put(
        "fixture/.config/workspace.json",
        &manifest(NORTH, env!("CARGO_PKG_VERSION")),
    );

    assert_ok(&machine.downgrade(&[]), "the downgrade");

    assert_eq!(machine.get("fixture/.config/workspace.json"), original);
    assert!(machine.sync("north").get("protocol").is_none());
}
