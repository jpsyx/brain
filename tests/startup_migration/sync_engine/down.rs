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
    machine.put("fixture/.config/workspace.json", &manifest(NORTH, RAISED));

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
    machine.put("fixture/.config/workspace.json", &manifest(NORTH, RAISED));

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
    machine.put("fixture/.config/workspace.json", &manifest(NORTH, RAISED));

    assert_ok(&machine.downgrade(&[]), "the downgrade");

    assert_eq!(machine.get("fixture/.config/workspace.json"), original);
    assert!(machine.sync("north").get("protocol").is_none());
}

/// A store path the user chose stays the workspace's across a downgrade:
/// the ledger kept on this Mac marks its blobs uploaded there.
#[test]
fn a_chosen_store_path_survives_a_downgrade_and_the_next_upgrade() {
    let machine = Machine::new(&[(
        "north",
        NORTH,
        Some(complete(BUCKET, &json!({"v2_path": "store"}))),
    )]);
    assert_ok(&machine.upgrade(), "the upgrade");
    assert_eq!(machine.sync("north")["v2_path"], "store");

    assert_ok(&machine.downgrade(&[]), "the downgrade");
    let north = machine.sync("north");
    assert!(north.get("v2_path").is_none(), "unbound: {north}");
    assert_ok(&machine.upgrade(), "the second upgrade");

    let north = machine.sync("north");
    assert_eq!(north["v2_path"], "store", "{north}");
    assert_eq!(north["exclude"], json!(["/store/**"]));
}

/// `brain sync setup` under the new engine writes the remote manifest with
/// its own version into a bucket the legacy engine never synced: there is
/// no original to put back, and the workspace is simply unbound.
#[test]
fn down_unbinds_a_workspace_the_new_engine_set_up_and_leaves_its_remote() {
    let machine = Machine::new(&[
        ("north", NORTH, Some(complete(BUCKET, &json!({})))),
        ("south", SOUTH, Some(complete("older", &json!({})))),
    ]);
    assert_ok(&machine.upgrade(), "the upgrade");
    let current = manifest(NORTH, env!("CARGO_PKG_VERSION"));
    machine.put("fixture/.config/workspace.json", &current);
    machine.put("fixture/.config/workspace-claims/member.json", b"{}");
    machine.put("fixture/brain-sync-v2/format.json", b"{}");
    let original = manifest(SOUTH, "0.105.0");
    machine.put("older/brain-sync-v2/legacy-manifest.json", &original);
    machine.put("older/.config/workspace.json", &manifest(SOUTH, RAISED));

    assert_ok(&machine.downgrade(&[]), "the downgrade");

    assert!(machine.sync("north").get("protocol").is_none());
    assert_eq!(machine.get("fixture/.config/workspace.json"), current);
    assert!(
        machine
            .calls()
            .iter()
            .all(|call| !(call.starts_with("copyto ") && call.contains("BRAIN:fixture/"))),
        "{:?}",
        machine.calls()
    );
    assert!(machine.sync("south").get("protocol").is_none());
    assert_eq!(machine.get("older/.config/workspace.json"), original);
}

/// A manifest below the sync engine's Brain was never raised, was already
/// restored by the other Mac, or was changed since: a rollback never writes
/// it (M7.6 B3).
#[test]
fn down_never_writes_a_remote_manifest_below_the_engine() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    machine.put(
        "fixture/brain-sync-v2/legacy-manifest.json",
        &manifest(NORTH, "0.105.0"),
    );
    let changed = manifest(NORTH, "0.111.0");
    machine.put("fixture/.config/workspace.json", &changed);

    let output = machine.downgrade(&[]);

    assert_ok(&output, "the downgrade");
    assert_eq!(machine.get("fixture/.config/workspace.json"), changed);
    let calls = machine.calls();
    assert!(
        calls.iter().all(|call| !call.starts_with("copyto ")),
        "{calls:?}"
    );
    assert!(!String::from_utf8_lossy(&output.stderr).contains("Restoring"));
    assert!(machine.sync("north").get("protocol").is_none());
}

/// Fields changed while the new engine ran stay; only the saved minimum
/// goes back (design 5, M7.6 B3).
#[test]
fn down_puts_back_only_the_minimum() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    machine.put(
        "fixture/brain-sync-v2/legacy-manifest.json",
        &manifest(NORTH, "0.105.0"),
    );
    machine.put(
        "fixture/.config/workspace.json",
        &with_ingress(&manifest(NORTH, RAISED), NEW_INGRESS),
    );

    let output = machine.downgrade(&[]);

    assert_ok(&output, "the downgrade");
    let restored: Value =
        serde_json::from_slice(&machine.get("fixture/.config/workspace.json")).expect("JSON");
    let expected: Value =
        serde_json::from_slice(&with_ingress(&manifest(NORTH, "0.105.0"), NEW_INGRESS))
            .expect("JSON");
    assert_eq!(restored, expected);
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("only its minimum Brain version goes back"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

