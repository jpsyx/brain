use super::*;

#[test]
fn global_logger_inits_binds_and_reports_its_session() {
    let temp = tempfile::tempdir().unwrap();
    let logs_dir = temp.path().join("logs");
    let guard = init_with(LogInitConfig {
        role: ProcessRole::Cli,
        workspace: Some("brain".to_owned()),
        verbose: false,
        stdout: false,
        logs_dir: Some(logs_dir.clone()),
        max_file_bytes: Some(64 * 1024),
    })
    .unwrap();
    log("hello global");
    let initial = current_log_path().expect("log path");
    assert!(initial.starts_with(&logs_dir), "{}", initial.display());
    assert!(
        initial
            .file_name()
            .expect("name")
            .to_string_lossy()
            .contains("__cli__brain__"),
        "{}",
        initial.display()
    );
    bind_workspace("family", Some("workspace-uuid"));
    let bound = current_log_path().expect("bound path");
    assert!(
        bound
            .file_name()
            .expect("name")
            .to_string_lossy()
            .contains("__family__"),
        "{}",
        bound.display()
    );
    let files = session_files();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, bound);
    assert!(files[0].is_current);
    let text = std::fs::read_to_string(&bound).unwrap();
    assert!(text.contains("brain start"), "{text}");
    assert!(text.contains("hello global"), "{text}");
    drop(guard);
}

fn run_brain(home: &Path, config: &Path, args: &[&str]) -> (u32, std::process::Output) {
    let child = Command::new(env!("CARGO_BIN_EXE_brain"))
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", config)
        .env("NO_COLOR", "1")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn brain");
    let pid = child.id();
    let output = child.wait_with_output().expect("brain output");
    (pid, output)
}

#[test]
fn fatal_exit_is_recorded_in_the_run_log() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let config = temp.path().join("config");
    let (_, repair) = run_brain(
        &home,
        &config,
        &[
            "workspace",
            "repair",
            "--manifest",
            "--local-user-id",
            "test-user",
        ],
    );
    assert!(
        repair.status.success(),
        "{}",
        String::from_utf8_lossy(&repair.stderr)
    );
    let (pid, output) = run_brain(
        &home,
        &config,
        &["-w", "no-such-workspace", "config", "get", "missing"],
    );
    assert!(!output.status.success(), "{output:?}");
    let logs_dir = home.join(".cache/brain/logs");
    let marker = format!("__p{pid}");
    let log_path = std::fs::read_dir(&logs_dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().contains(&marker))
        })
        .expect("run log for the failed pid");
    let text = std::fs::read_to_string(&log_path).unwrap();
    assert!(text.contains("fatal exit"), "{text}");
}

#[test]
fn read_only_status_creates_no_run_log() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let config = temp.path().join("config");
    let (_, output) = run_brain(&home, &config, &["server", "status"]);
    assert!(output.status.success(), "{output:?}");
    let logs_dir = home.join(".cache/brain/logs");
    let log_count = std::fs::read_dir(&logs_dir).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("log"))
            })
            .count()
    });
    assert_eq!(log_count, 0, "read-only probe wrote a run log");
}
