use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use brain::logging::index::{
    ActiveSessionPointer, runner_active_log_path, server_active_log_path,
    workspace_active_logs_path, write_active_pointer,
};
use brain::logging::{ProcessRole, SessionLogFile};
use chrono::{DateTime, Local, TimeZone as _};

const BRAIN_ID: &str = "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b";
const FAMILY_ID: &str = "e806258e-491a-436d-9db4-a5ca9903e0d4";

fn at(year: i32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> DateTime<Local> {
    Local
        .with_ymd_and_hms(year, month, day, hour, min, sec)
        .single()
        .expect("unambiguous local time")
}

fn executable(path: &Path, source: &str) {
    std::fs::write(path, source).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Rig {
    _temp: tempfile::TempDir,
    home: PathBuf,
    bin: PathBuf,
    logs_dir: PathBuf,
}

impl Rig {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        let bin = home.join("bin");
        std::fs::create_dir(&bin).unwrap();
        executable(
            &bin.join("open"),
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$EXPORT_ARGS\"\n",
        );
        executable(
            &bin.join("pbcopy"),
            "#!/bin/sh\n/bin/cat > \"$EXPORT_COPY\"\necho native-clipboard-diagnostic >&2\nif [ \"$EXPORT_EXIT\" = 7 ]; then exit 7; fi\nexit 0\n",
        );
        let logs_dir = home.join(".cache/brain/logs");
        std::fs::create_dir_all(&logs_dir).unwrap();
        let brain_root = home.join("brain-root");
        let family_root = home.join("family-root");
        for (root, id) in [(&brain_root, BRAIN_ID), (&family_root, FAMILY_ID)] {
            brain::workspace::WorkspaceManifest::new(
                brain::workspace::WorkspaceId::parse(id).unwrap(),
            )
            .write_new(root)
            .unwrap();
            std::fs::write(
                root.join(".config/config.json"),
                r#"{"skills_auto_sync":false}"#,
            )
            .unwrap();
        }
        let env_dir = home.join("config/brain");
        std::fs::create_dir_all(env_dir.join("migrations")).unwrap();
        std::fs::write(
            env_dir.join("migrations/version"),
            env!("CARGO_PKG_VERSION"),
        )
        .unwrap();
        let registry = serde_json::json!({
            "schema_version": brain::workspace::REGISTRY_SCHEMA_VERSION,
            "default_workspace": "brain",
            "workspaces": {
                "brain": {
                    "workspace_id": BRAIN_ID,
                    "root": brain_root,
                    "aliases": [],
                    "local_user_id": "tester",
                    "receiver_enabled": false,
                    "env": {}
                },
                "family": {
                    "workspace_id": FAMILY_ID,
                    "root": family_root,
                    "aliases": [],
                    "local_user_id": "tester",
                    "receiver_enabled": false,
                    "env": {}
                }
            }
        });
        std::fs::write(
            env_dir.join("env.json"),
            serde_json::to_vec_pretty(&registry).unwrap(),
        )
        .unwrap();
        Self {
            _temp: temp,
            home,
            bin,
            logs_dir,
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_brain"));
        command
            .env_clear()
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join("config"))
            .env("XDG_CACHE_HOME", self.home.join("cache"))
            .env("PATH", format!("{}:/usr/bin:/bin", self.bin.display()))
            .env("NO_COLOR", "1")
            .env("EXPORT_ARGS", self.home.join("opened"))
            .env("EXPORT_COPY", self.home.join("clipboard"))
            .current_dir(&self.home);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }

    fn write_log(&self, name: &str, content: &str) -> PathBuf {
        let path = self.logs_dir.join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    fn workspace_paths(&self, id: &str) -> brain::workspace::WorkspacePaths {
        brain::workspace::WorkspacePaths::new(
            &self.home,
            brain::workspace::WorkspaceId::parse(id).unwrap(),
        )
    }

    fn write_tui_pointer(&self, workspace_id: &str, files: Vec<SessionLogFile>, current: &Path) {
        let paths = self.workspace_paths(workspace_id);
        let pointer = ActiveSessionPointer {
            pid: std::process::id(),
            generation: None,
            started_at: files
                .first()
                .map_or_else(Local::now, |file| file.started_at),
            current_path: current.to_path_buf(),
            files,
        };
        write_active_pointer(&workspace_active_logs_path(&paths), &pointer).unwrap();
    }
}

fn session_file(
    path: PathBuf,
    role: ProcessRole,
    workspace: &str,
    started: DateTime<Local>,
    is_current: bool,
) -> SessionLogFile {
    SessionLogFile {
        path,
        role,
        workspace: workspace.to_owned(),
        started_at: started,
        ended_at: (!is_current).then_some(started),
        is_current,
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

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

#[test]
fn logs_list_and_search_filter_as_table_and_json() {
    let rig = Rig::new();
    let server = rig.write_log("2026-12-06T18-30-45__server__family__p1234.log", "srv\n");
    let tui = rig.write_log("2026-12-06T09-00-00__tui__brain__p111.log", "tui\n");
    let cli = rig.write_log("2026-12-05T09-00-00__cli__brain__p222.log", "cli\n");

    let output = rig.run(&["logs", "list", "server"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let table = stdout(&output);
    for heading in ["Date", "Time Range", "Role", "Workspace", "Size", "Path"] {
        assert!(table.contains(heading), "{table}");
    }
    assert!(table.contains(&server.display().to_string()), "{table}");
    assert!(!table.contains(&cli.display().to_string()), "{table}");

    let output = rig.run(&["logs", "list", "--role", "tui"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains(&tui.display().to_string()));
    assert!(!stdout(&output).contains(&server.display().to_string()));

    let output = rig.run(&["-w", "family", "logs", "list", "2026-12-06"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains(&server.display().to_string()));
    assert!(!stdout(&output).contains(&tui.display().to_string()));

    let output = rig.run(&["logs", "search", "2026-12-06", "brain"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains(&tui.display().to_string()));
    assert!(!stdout(&output).contains(&server.display().to_string()));

    let output = rig.run(&["logs", "list", "server", "--json"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let value: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    let entries = value.as_array().expect("json array");
    assert_eq!(entries.len(), 1, "{value}");
    assert_eq!(entries[0]["workspace"], "family");
    assert_eq!(entries[0]["role"], "server");

    let output = rig.run(&["logs", "list", "nonexistentword"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains('❌') || stderr(&output).contains("No"),
        "{}",
        stderr(&output)
    );

    let output = rig.run(&["logs", "list", "nonexistentword", "--json"]);
    assert!(!output.status.success());
    assert_eq!(stdout(&output).trim(), "[]", "{}", stdout(&output));

    // Unfiltered list and search still print the table when piped: only a
    // human terminal gets the interactive browser.
    for args in [vec!["logs", "list"], vec!["logs", "search"]] {
        let output = rig.run(&args);
        assert!(output.status.success(), "{args:?}: {}", stderr(&output));
        assert!(
            stdout(&output).contains(&server.display().to_string()),
            "{args:?}"
        );
        assert!(
            stdout(&output).contains(&tui.display().to_string()),
            "{args:?}"
        );
        assert!(
            stdout(&output).contains(&cli.display().to_string()),
            "{args:?}"
        );
    }
}

#[test]
fn logs_list_days_and_limit() {
    let rig = Rig::new();
    let today = Local::now().date_naive();
    let old_date = today - chrono::TimeDelta::days(30);
    let today_name = format!(
        "{}T09-00-00__tui__brain__p111.log",
        today.format("%Y-%m-%d")
    );
    let old_name = format!(
        "{}T09-00-00__tui__brain__p222.log",
        old_date.format("%Y-%m-%d")
    );
    let fresh = rig.write_log(&today_name, "fresh\n");
    let old = rig.write_log(&old_name, "old\n");

    let output = rig.run(&["logs", "list", "--days", "7"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains(&fresh.display().to_string()));
    assert!(!stdout(&output).contains(&old.display().to_string()));

    let output = rig.run(&["logs", "list", "--limit", "1"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        stdout(&output).matches(".log").count(),
        1,
        "{}",
        stdout(&output)
    );
    assert!(stdout(&output).contains(&fresh.display().to_string()));
}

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
    assert!(output.stdout.is_empty());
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
}

#[test]
fn logs_help_is_rich_and_side_effect_free_at_every_level() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let run_help = |args: &[&str]| -> Output {
        Command::new(env!("CARGO_BIN_EXE_brain"))
            .env_clear()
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
