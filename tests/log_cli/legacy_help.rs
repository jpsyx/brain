use super::fixture::*;
use super::*;

#[test]
fn logs_ls_alias_and_open_subcommand_match_the_legacy_forms() {
    let rig = Rig::new();
    let server = rig.write_log("2026-12-06T18-30-45__server__family__p1234.log", "srv\n");
    let output = rig.run(&["logs", "ls", "server"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains(&server.display().to_string()));

    let file = rig.home.join("run.log");
    std::fs::write(&file, "diagnostic line\n").unwrap();
    let output = rig
        .command()
        .args(["logs", "open"])
        .arg(&file)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(output.stdout.len(), 0);
    assert_eq!(
        std::fs::read_to_string(rig.home.join("opened")).unwrap(),
        format!("-t\n{}\n", file.display())
    );

    let output = rig
        .command()
        .args(["logs", "open"])
        .arg(&file)
        .arg("--copy")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        std::fs::read_to_string(rig.home.join("clipboard"))
            .unwrap()
            .contains("diagnostic line")
    );
}

#[test]
fn bare_logs_without_a_terminal_fails_with_exact_invocations() {
    let rig = Rig::new();
    rig.write_log("2026-12-06T09-00-00__tui__brain__p111.log", "tui\n");
    let output = rig.run(&["logs"]);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty(), "{}", stdout(&output));
    assert!(
        stderr(&output).contains("brain logs list"),
        "{}",
        stderr(&output)
    );
    assert!(
        stderr(&output).contains("brain logs path"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn logs_verbose_keeps_data_stdout_clean() {
    let rig = Rig::new();
    let tui_log = rig.write_log("2026-12-06T09-00-00__tui__brain__p111.log", "tui\n");

    let output = rig.run(&["--verbose", "logs", "path"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), tui_log.display().to_string());
    assert_eq!(stdout(&output).lines().count(), 1, "{}", stdout(&output));

    let output = rig.run(&["--verbose", "logs", "list", "tui", "--json"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let value: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(value.as_array().map(Vec::len), Some(1));

    for args in [
        vec!["--verbose", "logs", "path", "--json"],
        vec!["--verbose", "logs", "list", "--json"],
    ] {
        let output = rig.run(&args);
        assert!(output.status.success(), "{args:?}: {}", stderr(&output));
        let text = stdout(&output);
        assert!(
            serde_json::from_str::<serde_json::Value>(&text).is_ok(),
            "{args:?} stdout must be pure JSON with no log lines: {text}"
        );
        assert!(
            !text
                .lines()
                .any(|line| line.contains('T') && line.contains(" brain ")),
            "{args:?} leaked a timestamped log line: {text}"
        );
    }
}

#[test]
fn logs_help_is_rich_and_side_effect_free_at_every_level() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let run_help = |args: &[&str]| -> Output {
        Command::new(env!("CARGO_BIN_EXE_brain"))
            .env_clear()
            .env(brain_sync::durable::PLAIN_FSYNC_VAR, "1")
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("PATH", format!("{}:/usr/bin:/bin", home.display()))
            .env("NO_COLOR", "1")
            .args(args)
            .output()
            .unwrap()
    };

    let root = run_help(&["logs", "--help"]);
    assert!(root.status.success());
    let help = stdout(&root);
    assert!(help.contains("--copy"), "{help}");
    assert!(help.contains("Examples:"), "{help}");
    assert!(help.contains("path"), "{help}");

    for (args, needles) in [
        (
            vec!["logs", "path", "--help"],
            vec!["--role", "--all", "--json", "Examples:"],
        ),
        (
            vec!["logs", "list", "--help"],
            vec!["--role", "--days", "--limit", "--json", "Examples:"],
        ),
        (
            vec!["logs", "search", "--help"],
            vec!["--role", "--days", "--limit", "Examples:"],
        ),
        (vec!["logs", "open", "--help"], vec!["--copy", "Examples:"]),
        (vec!["logs", "path", "-h"], vec!["Examples:"]),
    ] {
        let output = run_help(&args);
        assert!(output.status.success(), "{args:?}: {}", stderr(&output));
        let text = stdout(&output);
        for needle in needles {
            assert!(text.contains(needle), "{args:?} missing {needle}:\n{text}");
        }
        // At least two worked examples per subcommand help.
        assert!(text.matches("brain logs").count() >= 2, "{args:?}:\n{text}");
    }
    assert_eq!(std::fs::read_dir(home).unwrap().count(), 0);
}
