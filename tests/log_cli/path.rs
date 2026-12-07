use super::fixture::*;
use super::*;

#[test]
fn logs_path_prefers_live_tui_pointer_over_newer_cli_log() {
    let rig = Rig::new();
    let tui_log = rig.write_log("2026-12-06T09-00-00__tui__brain__p111.log", "tui\n");
    let _newer_cli = rig.write_log("2026-12-06T18-00-00__cli__brain__p222.log", "cli\n");
    rig.write_tui_pointer(
        BRAIN_ID,
        vec![session_file(
            tui_log.clone(),
            ProcessRole::Tui,
            "brain",
            at(2026, 12, 6, 9, 0, 0),
            true,
        )],
        &tui_log,
    );

    let output = rig.run(&["logs", "path"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), tui_log.display().to_string());
    assert!(
        !stderr(&output).contains("latest finished"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn logs_path_all_prints_every_session_file() {
    let rig = Rig::new();
    let first = rig.write_log("2026-12-06T09-00-00__tui__brain__p111.log", "one\n");
    let second = rig.write_log("2026-12-06T10-00-00__tui__brain__p111__r002.log", "two\n");
    let server = rig.write_log("2026-12-06T09-30-00__server__global__p333.log", "srv\n");
    rig.write_tui_pointer(
        BRAIN_ID,
        vec![
            session_file(
                first.clone(),
                ProcessRole::Tui,
                "brain",
                at(2026, 12, 6, 9, 0, 0),
                false,
            ),
            session_file(
                second.clone(),
                ProcessRole::Tui,
                "brain",
                at(2026, 12, 6, 10, 0, 0),
                true,
            ),
            session_file(
                server.clone(),
                ProcessRole::Server,
                "global",
                at(2026, 12, 6, 9, 30, 0),
                true,
            ),
        ],
        &second,
    );

    let output = rig.run(&["logs", "path", "--all"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{}", stdout(&output));
    for expected in [&first, &second, &server] {
        assert!(
            lines.contains(&expected.display().to_string().as_str()),
            "{} missing from {}",
            expected.display(),
            stdout(&output)
        );
    }

    let output = rig.run(&["logs", "path", "--all", "--json"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let value: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(value.as_array().map(Vec::len), Some(3), "{value}");
}

#[test]
fn logs_path_server_uses_live_pointer_then_latest_finished() {
    let rig = Rig::new();
    let live = rig.write_log("2026-12-06T09-00-00__server__global__p333.log", "live\n");
    let newer = rig.write_log("2026-12-06T18-00-00__server__global__p444.log", "newer\n");
    let server_paths = brain::server::lifecycle::ServerPaths::from_home(&rig.home);
    let pointer = ActiveSessionPointer {
        pid: std::process::id(),
        generation: Some("gen-1".to_owned()),
        started_at: at(2026, 12, 6, 9, 0, 0),
        current_path: live.clone(),
        files: vec![session_file(
            live.clone(),
            ProcessRole::Server,
            "global",
            at(2026, 12, 6, 9, 0, 0),
            true,
        )],
    };
    write_active_pointer(&server_active_log_path(&server_paths), &pointer).unwrap();

    let output = rig.run(&["logs", "path", "--role", "server"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), live.display().to_string());

    let mut dead = pointer;
    dead.pid = 999_999;
    write_active_pointer(&server_active_log_path(&server_paths), &dead).unwrap();
    let output = rig.run(&["logs", "path", "--role", "server"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), newer.display().to_string());
    assert!(
        stderr(&output).contains("latest finished"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn logs_path_runner_uses_selected_workspace_pointer() {
    let rig = Rig::new();
    let runner = rig.write_log("2026-12-06T09-00-00__runner__family__p555.log", "run\n");
    let paths = rig.workspace_paths(FAMILY_ID);
    let pointer = ActiveSessionPointer {
        pid: std::process::id(),
        generation: None,
        started_at: at(2026, 12, 6, 9, 0, 0),
        current_path: runner.clone(),
        files: vec![session_file(
            runner.clone(),
            ProcessRole::Runner,
            "family",
            at(2026, 12, 6, 9, 0, 0),
            true,
        )],
    };
    write_active_pointer(&runner_active_log_path(&paths), &pointer).unwrap();

    let output = rig.run(&["-w", "family", "logs", "path", "--role", "runner"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), runner.display().to_string());
}

#[test]
fn logs_path_falls_back_with_broken_registry() {
    let rig = Rig::new();
    std::fs::remove_file(rig.home.join("config/brain/env.json")).unwrap();
    let cli_log = rig.write_log("2026-12-06T12-00-00__cli__brain__p222.log", "cli\n");
    let tui_log = rig.write_log("2026-12-06T11-00-00__tui__brain__p111.log", "tui\n");

    let output = rig.run(&["logs", "path", "--role", "cli"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), cli_log.display().to_string());
    assert!(
        stderr(&output).contains("latest finished"),
        "{}",
        stderr(&output)
    );

    let output = rig.run(&["logs", "path"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), tui_log.display().to_string());
}

#[test]
fn logs_path_json_and_copy_report_honestly() {
    let rig = Rig::new();
    let tui_log = rig.write_log("2026-12-06T09-00-00__tui__brain__p111.log", "tui\n");

    let output = rig.run(&["logs", "path", "--json"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let value: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(
        value.get("path").and_then(serde_json::Value::as_str),
        Some(tui_log.display().to_string().as_str()),
        "{value}"
    );

    let output = rig.run(&["logs", "path", "--copy"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), tui_log.display().to_string());
    assert_eq!(
        std::fs::read_to_string(rig.home.join("clipboard")).unwrap(),
        tui_log.display().to_string()
    );
    assert!(stderr(&output).contains("✓ Copied"), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("via pbcopy"),
        "{}",
        stderr(&output)
    );

    let output = rig
        .command()
        .env("EXPORT_EXIT", "7")
        .args(["logs", "path", "--copy"])
        .output()
        .unwrap();
    assert!(!output.status.success(), "{}", stdout(&output));
    assert!(stderr(&output).contains('❌'), "{}", stderr(&output));
    assert!(!stderr(&output).contains("✓ Copied"), "{}", stderr(&output));
}

#[test]
fn logs_path_no_logs_exits_one_with_recovery_hint() {
    let rig = Rig::new();
    let output = rig.run(&["logs", "path"]);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty(), "{}", stdout(&output));
    assert!(stderr(&output).contains('❌'), "{}", stderr(&output));
    assert!(stderr(&output).contains('⚠'), "{}", stderr(&output));
}
