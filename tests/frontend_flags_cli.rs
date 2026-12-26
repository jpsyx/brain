use std::process::Command;

#[test]
fn conflicting_frontend_flags_exit_before_startup_side_effects() {
    for arguments in [
        vec!["--claude", "--codex"],
        vec!["-cl", "-pi"],
        vec!["--claude", "tasks", "today", "-cx"],
        vec!["tasks", "--pi", "today", "--codex"],
        vec!["--codex", "-cx", "tasks", "today", "-pi"],
    ] {
        let home = tempfile::tempdir().expect("temporary home");
        let output = Command::new(env!("CARGO_BIN_EXE_brain"))
            .args(&arguments)
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", home.path().join("config"))
            .env("NO_COLOR", "1")
            .output()
            .expect("run brain conflict");

        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(output.stdout.is_empty(), "{arguments:?}");
        assert_eq!(
            String::from_utf8(output.stderr).expect("UTF-8 stderr"),
            "🔴 Choose one agent frontend: --claude, --codex, or --pi.\n",
            "{arguments:?}"
        );
        assert_eq!(
            std::fs::read_dir(home.path())
                .expect("read temporary home")
                .count(),
            0,
            "{arguments:?} touched HOME"
        );
    }
}

#[test]
fn the_removed_opencode_selector_explains_itself_before_startup_side_effects() {
    for arguments in [
        vec!["--open-code"],
        vec!["-oc"],
        vec!["tasks", "today", "-oc"],
        vec!["tasks", "--open-code", "today", "--codex"],
    ] {
        let home = tempfile::tempdir().expect("temporary home");
        let output = Command::new(env!("CARGO_BIN_EXE_brain"))
            .args(&arguments)
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", home.path().join("config"))
            .env("NO_COLOR", "1")
            .output()
            .expect("run brain with the removed selector");

        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(output.stdout.is_empty(), "{arguments:?}");
        assert_eq!(
            String::from_utf8(output.stderr).expect("UTF-8 stderr"),
            "🔴 Brain 0.124.0 removed OpenCode support, so --open-code and -oc no longer work. Choose --claude, --codex, or --pi.\n",
            "{arguments:?}"
        );
        assert_eq!(
            std::fs::read_dir(home.path())
                .expect("read temporary home")
                .count(),
            0,
            "{arguments:?} touched HOME"
        );
    }
}

#[test]
fn help_no_longer_offers_the_removed_opencode_selector() {
    let home = tempfile::tempdir().expect("temporary home");
    let output = Command::new(env!("CARGO_BIN_EXE_brain"))
        .arg("--help")
        .env("HOME", home.path())
        .output()
        .expect("run brain help");
    let help = String::from_utf8(output.stdout).expect("UTF-8 help");
    assert!(help.contains("--claude"), "{help}");
    assert!(!help.to_lowercase().contains("open-code"), "{help}");
    assert!(!help.to_lowercase().contains("opencode"), "{help}");
}
