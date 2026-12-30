use std::fs;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

fn assert_repaired(fixture: &Fixture) {
    assert_eq!(stamp(fixture), env!("CARGO_PKG_VERSION"));
    assert!(hooks_match(fixture, "scripts"));
    for root in [&fixture.family, &fixture.work] {
        for (name, expected) in HOOKS.into_iter().zip([0o755, 0o755, 0o755, 0o644]) {
            assert_eq!(
                mode(&root.join(".brain/hooks").join(name)),
                expected,
                "{name}"
            );
        }
        for path in [".claude/settings.json", ".codex/hooks.json"] {
            let path = root.join(path);
            assert_eq!(mode(&path), 0o644);
            for (event, file) in [("SessionStart", HOOKS[0]), ("Stop", HOOKS[1])] {
                let commands = configured_commands(&path, event);
                assert_eq!(commands.len(), 1);
                assert!(commands[0].contains(file));
            }
        }
    }
}

fn interrupted_upgrade(run: impl FnOnce(&Fixture) -> Output) {
    let fixture = machine_on_the_last_release();
    let hooks = fixture.family.join(".brain/hooks");
    for name in HOOKS {
        let path = hooks.join(name);
        fs::write(&path, fs::read(repository("scripts").join(name)).unwrap()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    }
    let exact = hooks.join("pi_brain_extension.ts");
    let original = fs::metadata(&exact).unwrap().ino();

    succeeded(&run(&fixture));

    assert_repaired(&fixture);
    assert_eq!(fs::metadata(exact).unwrap().ino(), original);
}

#[test]
fn ordinary_startup_finishes_an_interrupted_upgrade_with_current_scripts() {
    interrupted_upgrade(|fixture| fixture.run(&["workspace", "list"]));
}

#[test]
fn explicit_handoff_finishes_an_interrupted_upgrade_with_current_scripts() {
    interrupted_upgrade(explicit_up);
}

#[test]
fn a_patch_upgrade_repairs_settings_even_when_every_script_is_exact() {
    let fixture = machine_with_a_record();
    fs::write(
        fixture.xdg_config.join("brain/migrations/version"),
        "0.125.0\n",
    )
    .unwrap();
    let missing = fixture.work.join(".claude/settings.json");
    fs::remove_file(&missing).unwrap();
    let settings = fixture.work.join(".codex/hooks.json");
    fs::write(&settings, br#"{"keep":true}"#).unwrap();
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o600)).unwrap();

    succeeded(&fixture.run(&["workspace", "list"]));

    assert!(missing.is_file());
    assert_repaired(&fixture);
    let document: Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
    assert_eq!(document["keep"], true);
    let exact = fs::metadata(&settings).unwrap().ino();
    succeeded(&explicit_up(&fixture));
    assert_eq!(fs::metadata(&settings).unwrap().ino(), exact);
}

/// Move a workspace that Brain already set up, and link its old path to it.
fn move_behind_a_link(root: &Path) -> PathBuf {
    let moved = root.with_file_name("moved");
    fs::rename(root, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, root).unwrap();
    moved
}

#[test]
fn a_linked_root_that_needs_no_write_stays_usable() {
    let fixture = machine_with_a_record();
    let hooks = move_behind_a_link(&fixture.work).join(".brain/hooks");
    let inodes = || HOOKS.map(|name| fs::metadata(hooks.join(name)).unwrap().ino());
    let before = inodes();

    // The same version, and a patch upgrade that reconciles ownership again.
    for recorded in [env!("CARGO_PKG_VERSION"), "0.125.0"] {
        fs::write(
            fixture.xdg_config.join("brain/migrations/version"),
            format!("{recorded}\n"),
        )
        .unwrap();

        succeeded(&fixture.run(&["workspace", "list"]));

        assert_repaired(&fixture);
        assert_eq!(inodes(), before);
    }
}

#[test]
fn no_managed_file_is_written_through_a_linked_root() {
    type Change = fn(&Path);

    fn remove(path: &Path) {
        fs::remove_file(path).unwrap();
    }
    fn restrict(path: &Path) {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    fn empty(path: &Path) {
        fs::write(path, "{}").unwrap();
    }
    let changes: [(&str, Change); 3] = [
        (".brain/hooks/agent_session_stop_hook.py", remove),
        (".brain/hooks/pi_brain_extension.ts", restrict),
        (".codex/hooks.json", empty),
    ];
    for (name, change) in changes {
        let fixture = machine_with_a_record();
        let path = move_behind_a_link(&fixture.work).join(name);
        change(&path);
        let state = || {
            fs::metadata(&path)
                .ok()
                .map(|found| (found.ino(), found.mode(), fs::read(&path).unwrap()))
        };
        let before = state();

        let output = fixture.run(&["workspace", "list"]);

        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{name}: {stderr}");
        assert!(
            stderr.contains("refusing unsafe workspace root"),
            "{stderr}"
        );
        assert_eq!(state(), before, "{name}");
    }
}
