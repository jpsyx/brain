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
            "🔴 Choose one agent frontend: --claude, --codex, --open-code, or --pi.\n",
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
