#[test]
fn prompt_free_migration_upgrades_reconciles_and_downgrades_to_0_120_2_cleanly() {
    let fixture = Fixture::new();

    // Ordinary startup upgrades to 0.121.0 prompt-free layout.
    let up = fixture.run(&["server", "status"]);
    assert!(
        up.status.success(),
        "{}",
        String::from_utf8_lossy(&up.stderr)
    );
    for root in [&fixture.family, &fixture.work] {
        assert!(root.join(".brain/hooks/pi_brain_extension.ts").is_file());
        assert!(
            configured_commands(&root.join(".claude/settings.json"), "SessionStart")[0]
                .contains("BRAIN_LIFECYCLE_DIR")
        );
        assert!(
            configured_commands(&root.join(".codex/hooks.json"), "SessionStart")[0]
                .contains("BRAIN_LIFECYCLE_DIR")
        );
    }

    // A missing managed extension self-heals on the next invocation.
    std::fs::remove_file(fixture.family.join(".brain/hooks/pi_brain_extension.ts")).unwrap();
    let heal = fixture.run(&["server", "status"]);
    assert!(
        heal.status.success(),
        "{}",
        String::from_utf8_lossy(&heal.stderr)
    );
    assert!(
        fixture
            .family
            .join(".brain/hooks/pi_brain_extension.ts")
            .is_file()
    );

    // Explicit downgrade to 0.120.2 restores baseline layout cleanly, including
    // the OpenCode plugin that version still runs.
    let down = fixture.acknowledged_down("0.120.2");
    assert!(
        down.status.success(),
        "{}",
        String::from_utf8_lossy(&down.stderr)
    );
    for root in [&fixture.family, &fixture.work] {
        assert!(root.join(".opencode/plugins/brain.js").is_file());
        assert!(!root.join(".brain/hooks/opencode_brain_plugin.js").exists());
        assert!(
            !configured_commands(&root.join(".claude/settings.json"), "SessionStart")[0]
                .contains("BRAIN_LIFECYCLE_DIR")
        );
        assert!(
            !configured_commands(&root.join(".codex/hooks.json"), "SessionStart")[0]
                .contains("BRAIN_LIFECYCLE_DIR")
        );
    }
}
