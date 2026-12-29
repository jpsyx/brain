use std::fs;
use std::os::unix::fs::PermissionsExt as _;

fn while_read_only(path: &Path, run: impl FnOnce() -> Output) -> Output {
    fs::create_dir_all(path).unwrap();
    let previous = fs::metadata(path).unwrap().permissions();
    fs::set_permissions(path, fs::Permissions::from_mode(0o555)).unwrap();
    let output = run();
    fs::set_permissions(path, previous).unwrap();
    output
}

fn stamp(fixture: &Fixture) -> String {
    fs::read_to_string(fixture.xdg_config.join("brain/migrations/version"))
        .unwrap()
        .trim()
        .to_owned()
}

fn blocked_upgrade(directory: &str) {
    let fixture = machine_on_the_last_release();
    let output = while_read_only(&fixture.work.join(directory), || {
        fixture.run(&["workspace", "list"])
    });

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(hooks_match(&fixture, FROZEN), "{stderr}");
    assert!(nothing_is_left(&fixture));
    assert!(!fixture.family.join(".claude/settings.json").exists());
    assert!(!fixture.family.join(".codex/hooks.json").exists());
    assert_eq!(stamp(&fixture), LAST_WITHOUT_OWNERSHIP);

    succeeded(&fixture.run(&["workspace", "list"]));
    assert!(hooks_match(&fixture, "scripts"));
}

#[test]
fn a_later_read_only_hooks_directory_blocks_the_whole_upgrade() {
    blocked_upgrade(".brain/hooks");
}

#[test]
fn a_later_read_only_claude_directory_blocks_the_whole_upgrade() {
    blocked_upgrade(".claude");
}

#[test]
fn a_later_read_only_codex_directory_blocks_the_whole_upgrade() {
    blocked_upgrade(".codex");
}

#[test]
fn a_missing_hooks_directory_needs_a_writable_ancestor_before_reconciliation() {
    let fixture = machine_with_a_record();
    let first = fixture.family.join(".brain/hooks").join(HOOKS[0]);
    fs::remove_file(&first).unwrap();
    fs::remove_dir_all(fixture.work.join(".brain/hooks")).unwrap();
    let output = while_read_only(&fixture.work.join(".brain"), || {
        fixture.run(&["workspace", "list"])
    });

    assert!(!output.status.success());
    assert!(
        !first.exists(),
        "an earlier migration rewrote the first workspace"
    );
    assert!(!fixture.work.join(".brain/hooks").exists());
}

#[test]
fn a_later_read_only_hooks_directory_blocks_downgrade_before_claim_recovery() {
    let fixture = machine_with_a_record();
    let record = protection::abandoned_launch(&fixture);
    record
        .execute("UPDATE launches SET state = 'claimed'", [])
        .unwrap();
    let file = &record_files(&fixture)[0];
    let original = fs::read(file).unwrap();
    let output = while_read_only(&fixture.work.join(".brain/hooks"), || {
        fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
    });

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(hooks_match(&fixture, "scripts"), "{stderr}");
    assert_eq!(stamp(&fixture), env!("CARGO_PKG_VERSION"));
    assert!(
        fs::read(file).unwrap() == original,
        "cleanup ran before preflight"
    );

    succeeded(&fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn no_write_access_is_needed_for_hooks_already_at_the_target() {
    let fixture = machine_with_a_record();
    let hooks = fixture.work.join(".brain/hooks");
    for name in HOOKS {
        let path = hooks.join(name);
        let previous = fs::metadata(&path).unwrap().permissions();
        fs::copy(repository(FROZEN).join(name), &path).unwrap();
        fs::set_permissions(path, previous).unwrap();
    }

    let output = while_read_only(&hooks, || fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));

    succeeded(&output);
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn crossing_opencode_checks_a_later_hook_write_even_when_ownership_would_skip_it() {
    let fixture = machine_with_a_record();
    let hooks = fixture.work.join(".brain/hooks");
    for name in HOOKS {
        fs::write(
            hooks.join(name),
            fs::read(repository(FROZEN).join(name)).unwrap(),
        )
        .unwrap();
    }
    let output = while_read_only(&hooks, || fixture.acknowledged_down("0.123.1"));

    assert!(!output.status.success());
    assert_eq!(record_files(&fixture).len(), 1);
    assert_eq!(
        fs::read(fixture.family.join(".brain/hooks").join(HOOKS[0])).unwrap(),
        fs::read(repository("scripts").join(HOOKS[0])).unwrap()
    );
}

#[test]
fn crossing_opencode_checks_a_later_skill_link_before_ownership_recovery() {
    let fixture = machine_with_a_record();
    let links = fixture.work.join(".claude/skills");
    fs::create_dir_all(&links).unwrap();
    std::os::unix::fs::symlink("../../.agents/skills/custom", links.join("custom")).unwrap();
    let output = while_read_only(&fixture.work.join(".opencode/skills"), || {
        fixture.acknowledged_down("0.123.1")
    });

    assert!(!output.status.success());
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(record_files(&fixture).len(), 1);
}
