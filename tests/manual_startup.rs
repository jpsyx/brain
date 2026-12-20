use std::process::Command;

#[test]
fn cli_accepts_no_manual_sessions_for_tui_invocations_and_respects_terminator() {
    for args in [
        vec!["brain", "--no-manual-sessions"],
        vec!["brain", "tasks", "--no-manual-sessions"],
        vec!["brain", "tasks", "today", "--no-manual-sessions", "-cx"],
        vec!["brain", "--no-manual-sessions", "tasks", "search", "alpha"],
        vec![
            "brain",
            "--no-manual-sessions",
            "-b",
            "brain",
            "--with-receiver",
        ],
    ] {
        let cli = brain::cli::try_parse_from(args.iter().copied())
            .unwrap_or_else(|err| panic!("expected {args:?} to parse: {err}"));
        assert!(cli.no_manual_sessions, "expected flag set for {args:?}");
        assert!(
            cli.validate_no_manual_sessions().is_ok(),
            "expected valid TUI invocation for {args:?}"
        );
    }

    let after_terminator =
        brain::cli::try_parse_from(["brain", "tasks", "--", "--no-manual-sessions"]).unwrap();
    assert!(!after_terminator.no_manual_sessions);
}

#[test]
fn cli_rejects_no_manual_sessions_for_non_tui_and_mutation_commands() {
    for args in [
        vec!["brain", "tasks", "today", "--no-tui", "--no-manual-sessions"],
        vec!["brain", "tasks", "doctor", "--no-manual-sessions"],
        vec!["brain", "tasks", "complete", "t1", "--no-manual-sessions"],
        vec!["brain", "config", "list", "--no-manual-sessions"],
        vec!["brain", "workspace", "list", "--no-manual-sessions"],
    ] {
        let cli = brain::cli::try_parse_from(args.iter().copied())
            .unwrap_or_else(|err| panic!("expected {args:?} to parse: {err}"));
        assert!(cli.no_manual_sessions);
        assert!(
            cli.validate_no_manual_sessions().is_err(),
            "expected validation error for non-TUI invocation {args:?}"
        );
    }
}

#[test]
fn subprocess_rejects_non_tui_no_manual_sessions_before_dispatch_side_effects() {
    let bin = env!("CARGO_BIN_EXE_brain");
    let output = Command::new(bin)
        .args(["config", "list", "--no-manual-sessions"])
        .output()
        .expect("run brain binary");
    assert!(
        !output.status.success(),
        "expected non-zero exit for non-TUI --no-manual-sessions"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--no-manual-sessions"),
        "expected themed usage guidance in stderr, got: {stderr}"
    );
}
