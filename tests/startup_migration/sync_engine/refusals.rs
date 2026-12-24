// What `down` refuses, and what it leaves when a write fails part way
// (plan unit M6.1).

#[test]
fn down_fails_cleanly_when_the_remote_is_unreachable() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    let before: Value = serde_json::from_slice(&machine.registry_bytes()).expect("before JSON");

    let output = machine.downgrade(&[("FAKE_RCLONE_UNREACHABLE", "1")]);

    assert!(!output.status.success(), "the downgrade must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("north"), "{stderr}");
    assert!(stderr.contains("needs the network"), "{stderr}");
    assert!(stderr.contains("workspace manifest"), "{stderr}");
    assert_eq!(machine.sync("north")["protocol"], 2);
    let after: Value = serde_json::from_slice(&machine.registry_bytes()).expect("after JSON");
    assert_eq!(
        after["workspaces"], before["workspaces"],
        "no workspace record changed"
    );
}

#[test]
fn down_refuses_a_saved_manifest_of_another_workspace() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    machine.put(
        "fixture/brain-sync-v2/legacy-manifest.json",
        &manifest(SOUTH, "0.105.0"),
    );
    let raised = manifest(NORTH, env!("CARGO_PKG_VERSION"));
    machine.put("fixture/.config/workspace.json", &raised);

    let output = machine.downgrade(&[]);

    assert!(!output.status.success(), "the downgrade must refuse");
    assert_eq!(machine.get("fixture/.config/workspace.json"), raised);
    assert_eq!(machine.sync("north")["protocol"], 2);
}

#[test]
fn down_refuses_a_bound_block_without_credentials() {
    let block = json!({"enabled": true, "b2_bucket": BUCKET, "protocol": 2});
    let machine = Machine::new(&[("north", NORTH, Some(block.clone()))]);

    let output = machine.downgrade(&[]);

    assert!(!output.status.success(), "the downgrade must refuse");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("north"), "{stderr}");
    assert!(stderr.contains("credentials"), "{stderr}");
    assert_eq!(machine.sync("north"), block, "nothing changed");
}

/// A legacy tree the legacy engine synced, whose raised manifest lost its
/// original: unbinding would leave an older Brain refused.
#[test]
fn down_refuses_a_raised_remote_manifest_with_no_saved_copy() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    let raised = manifest(NORTH, env!("CARGO_PKG_VERSION"));
    machine.put("fixture/.config/workspace.json", &raised);
    machine.put("fixture/notes/plan.md", b"# Plan\n");

    let output = machine.downgrade(&[]);

    assert!(!output.status.success(), "the downgrade must refuse");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("north"), "{stderr}");
    assert!(stderr.contains("no saved copy"), "{stderr}");
    assert_eq!(machine.get("fixture/.config/workspace.json"), raised);
    assert_eq!(machine.sync("north")["protocol"], 2);
}

#[test]
fn a_failed_write_keeps_its_workspace_bound_and_names_the_ones_returned() {
    let machine = Machine::new(&[
        ("north", NORTH, Some(complete("alpha-bucket", &json!({})))),
        ("south", SOUTH, Some(complete("beta-bucket", &json!({})))),
    ]);
    assert_ok(&machine.upgrade(), "the upgrade");
    for (bucket, id) in [("alpha-bucket", NORTH), ("beta-bucket", SOUTH)] {
        machine.put(
            &format!("{bucket}/brain-sync-v2/legacy-manifest.json"),
            &manifest(id, "0.105.0"),
        );
        machine.put(
            &format!("{bucket}/.config/workspace.json"),
            &manifest(id, RAISED),
        );
    }

    let output = machine.downgrade(&[("FAKE_RCLONE_REFUSE_WRITE", "beta-bucket")]);

    assert!(!output.status.success(), "the downgrade must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("south stays on the new sync engine"),
        "{stderr}"
    );
    assert!(stderr.contains("already returned: north"), "{stderr}");
    assert!(!stderr.contains("Nothing was changed"), "{stderr}");
    assert!(machine.sync("north").get("protocol").is_none());
    assert_eq!(
        machine.get("alpha-bucket/.config/workspace.json"),
        manifest(NORTH, "0.105.0")
    );
    assert_eq!(machine.sync("south")["protocol"], 2);
}

/// One workspace that cannot return does not hold back another that can;
/// the failure names the workspace and says how to go on.
#[test]
fn a_workspace_that_cannot_return_does_not_hold_back_the_others() {
    let machine = Machine::new(&[
        ("north", NORTH, Some(complete(BUCKET, &json!({})))),
        ("south", SOUTH, Some(complete("older", &json!({})))),
    ]);
    assert_ok(&machine.upgrade(), "the upgrade");
    let raised = manifest(NORTH, env!("CARGO_PKG_VERSION"));
    machine.put("fixture/.config/workspace.json", &raised);
    machine.put("fixture/notes/plan.md", b"# Plan\n");
    let original = manifest(SOUTH, "0.105.0");
    machine.put("older/brain-sync-v2/legacy-manifest.json", &original);
    machine.put("older/.config/workspace.json", &manifest(SOUTH, RAISED));

    let output = machine.downgrade(&[]);

    assert!(!output.status.success(), "the downgrade must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("north stays on the new sync engine"),
        "{stderr}"
    );
    assert!(stderr.contains("already returned: south"), "{stderr}");
    assert!(stderr.contains("run the downgrade again"), "{stderr}");
    assert_eq!(machine.sync("north")["protocol"], 2);
    assert_eq!(machine.get("fixture/.config/workspace.json"), raised);
    assert!(machine.sync("south").get("protocol").is_none());
    assert_eq!(machine.get("older/.config/workspace.json"), original);
}

/// A Brain newer than the sync engine raised the manifest further: no older
/// Brain can sync it, so its rollback is refused (M7.6 B3, owner answer Q2).
#[test]
fn down_refuses_a_remote_manifest_raised_above_the_engine() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    machine.put(
        "fixture/brain-sync-v2/legacy-manifest.json",
        &manifest(NORTH, "0.105.0"),
    );
    let newer = manifest(NORTH, "0.200.0");
    machine.put("fixture/.config/workspace.json", &newer);

    let output = machine.downgrade(&[]);

    assert!(!output.status.success(), "the downgrade must refuse");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(
            "the remote workspace manifest of north requires Brain 0.200.0, newer than the sync engine; no older Brain can sync it, so it stays on the new engine"
        ),
        "{stderr}"
    );
    assert!(
        stderr.contains("north stays on the new sync engine"),
        "{stderr}"
    );
    assert_eq!(machine.get("fixture/.config/workspace.json"), newer);
    assert_eq!(machine.sync("north")["protocol"], 2);
}
