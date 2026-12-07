use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use brain::logging::index::{
    ActiveSessionPointer, discover_logs, matches_query, read_live_active_pointer,
    remove_active_pointer, runner_active_log_path, server_active_log_path, write_active_pointer,
    workspace_active_logs_path,
};
use brain::logging::naming::{build_log_filename, parse_log_filename, sanitize_workspace_slug};
use brain::logging::retention::{rotate_server_log_if_large, run_cleanup, run_cleanup_if_due};
use brain::logging::writer::Logger;
use brain::logging::{
    LogInitConfig, ProcessRole, SessionLogFile, bind_workspace, daily_hook_log_path,
    format_error_chain, init_with, log, logs_dir_from_home, path as current_log_path,
    session_files,
};
use chrono::{DateTime, Local, NaiveDate, TimeZone as _};

fn at(year: i32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> DateTime<Local> {
    Local
        .with_ymd_and_hms(year, month, day, hour, min, sec)
        .single()
        .expect("unambiguous local time")
}

fn touch_old(path: &Path, stamp: &str) {
    let status = Command::new("touch")
        .args(["-t", stamp])
        .arg(path)
        .status()
        .expect("touch");
    assert!(status.success(), "touch {stamp} {}", path.display());
}

#[test]
fn role_strings_round_trip() {
    for role in [
        ProcessRole::Tui,
        ProcessRole::Server,
        ProcessRole::Runner,
        ProcessRole::Cli,
        ProcessRole::Migration,
        ProcessRole::Hook,
        ProcessRole::Install,
        ProcessRole::Unknown,
    ] {
        assert_eq!(ProcessRole::parse(role.as_str()), role);
        assert!(!role.display_label().is_empty());
    }
    assert_eq!(ProcessRole::parse("nonsense"), ProcessRole::Unknown);
}

#[test]
fn workspace_slug_is_lowercase_ascii_bounded_with_global_fallback() {
    assert_eq!(sanitize_workspace_slug("Family_Brain"), "family-brain");
    assert_eq!(sanitize_workspace_slug("  My Brain!! "), "my-brain");
    assert_eq!(sanitize_workspace_slug(""), "global");
    assert_eq!(sanitize_workspace_slug("!!!"), "global");
    let long = sanitize_workspace_slug(&"a".repeat(80));
    assert_eq!(long.len(), 48);
    let hyphen_edge = sanitize_workspace_slug(&format!("{}-bcdef", "a".repeat(47)));
    assert!(hyphen_edge.len() <= 48, "{hyphen_edge}");
    assert!(!hyphen_edge.ends_with('-'), "{hyphen_edge}");
}

#[test]
fn filename_build_and_parse_round_trip() {
    let started = at(2026, 12, 6, 18, 30, 45);
    let name = build_log_filename(started, ProcessRole::Tui, "Brain", 1234, None);
    assert_eq!(name, "2026-12-06T18-30-45__tui__brain__p1234.log");
    let parsed = parse_log_filename(&name).expect("parse built name");
    assert_eq!(parsed.role, ProcessRole::Tui);
    assert_eq!(parsed.workspace, "brain");
    assert_eq!(parsed.pid, Some(1234));
    assert_eq!(parsed.part, None);
    assert!(!parsed.daily);
    assert_eq!(
        parsed.date,
        NaiveDate::from_ymd_opt(2026, 12, 6).expect("date")
    );
    assert_eq!(parsed.started_at, started);

    let rotated = build_log_filename(started, ProcessRole::Server, "family", 99, Some(2));
    assert_eq!(
        rotated,
        "2026-12-06T18-30-45__server__family__p99__r002.log"
    );
    let parsed = parse_log_filename(&rotated).expect("parse rotated");
    assert_eq!(parsed.part, Some(2));
    assert_eq!(parsed.role, ProcessRole::Server);

    assert!(parse_log_filename("hello.log").is_none());
    assert!(parse_log_filename("not-a-log.txt").is_none());
}

#[test]
fn daily_hook_path_uses_daily_naming_and_parses() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 6).expect("date");
    let path = daily_hook_log_path(Path::new("/logs"), "Family", date);
    assert_eq!(
        path,
        PathBuf::from("/logs/2026-12-06T00-00-00__hook__family__daily.log")
    );
    let parsed = parse_log_filename(
        path.file_name()
            .expect("file name")
            .to_str()
            .expect("utf8 name"),
    )
    .expect("parse daily");
    assert!(parsed.daily);
    assert_eq!(parsed.role, ProcessRole::Hook);
    assert_eq!(parsed.pid, None);
}

#[test]
fn logs_dir_lives_under_home_cache() {
    assert_eq!(
        logs_dir_from_home(Path::new("/home/tester")),
        PathBuf::from("/home/tester/.cache/brain/logs")
    );
}

#[test]
fn writer_rotates_at_the_injected_size_limit() {
    let temp = tempfile::tempdir().unwrap();
    let logs_dir = temp.path().join("logs");
    let mut logger = Logger::create_at(
        &logs_dir,
        ProcessRole::Tui,
        Some("brain"),
        256,
        at(2026, 12, 6, 18, 30, 45),
        4242,
    )
    .unwrap();
    for index in 0..12 {
        logger.write_message(&format!(
            "event {index} {}",
            "payload ".repeat(6)
        ));
    }
    let files = logger.session_files();
    assert!(files.len() >= 2, "{files:?}");
    assert!(files[0].ended_at.is_some());
    assert!(!files[0].is_current);
    assert!(files.last().expect("current").is_current);
    let first_name = files[0]
        .path
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    assert!(first_name.ends_with("__p4242.log"), "{first_name}");
    let second_name = files[1]
        .path
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    assert!(second_name.contains("__r002"), "{second_name}");
    let first_text = std::fs::read_to_string(&files[0].path).unwrap();
    assert!(first_text.contains("logging rotating"), "{first_text}");
    let second_text = std::fs::read_to_string(&files[1].path).unwrap();
    assert!(second_text.contains("logging continued"), "{second_text}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let dir_mode = std::fs::metadata(&logs_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        let file_mode =
            std::fs::metadata(&files[0].path).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600);
    }
}

#[test]
fn writer_collision_retries_with_r001_without_clobbering() {
    let temp = tempfile::tempdir().unwrap();
    let logs_dir = temp.path().join("logs");
    std::fs::create_dir_all(&logs_dir).unwrap();
    let started = at(2026, 12, 6, 18, 30, 45);
    let existing = logs_dir.join(build_log_filename(
        started,
        ProcessRole::Tui,
        "brain",
        4242,
        None,
    ));
    std::fs::write(&existing, "keep me\n").unwrap();
    let logger = Logger::create_at(&logs_dir, ProcessRole::Tui, Some("brain"), 0, started, 4242)
        .unwrap();
    let name = logger
        .current_path()
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    assert!(name.ends_with("__r001.log"), "{name}");
    assert_eq!(std::fs::read_to_string(&existing).unwrap(), "keep me\n");
}

#[test]
fn writer_bind_workspace_renames_and_keeps_writing() {
    let temp = tempfile::tempdir().unwrap();
    let logs_dir = temp.path().join("logs");
    let mut logger = Logger::create_at(
        &logs_dir,
        ProcessRole::Cli,
        None,
        0,
        at(2026, 12, 6, 18, 30, 45),
        777,
    )
    .unwrap();
    let old_path = logger.current_path().to_path_buf();
    assert!(
        old_path
            .file_name()
            .expect("name")
            .to_string_lossy()
            .contains("__global__")
    );
    logger.write_message("before bind");
    logger.bind_workspace("family", Some("uuid-1"));
    let new_path = logger.current_path().to_path_buf();
    assert!(
        new_path
            .file_name()
            .expect("name")
            .to_string_lossy()
            .contains("__family__"),
        "{}",
        new_path.display()
    );
    assert!(!old_path.exists(), "renamed away from {}", old_path.display());
    logger.write_message("after bind");
    let text = std::fs::read_to_string(&new_path).unwrap();
    assert!(text.contains("before bind"), "{text}");
    assert!(
        text.contains("workspace bound name=family id=uuid-1"),
        "{text}"
    );
    assert!(text.contains("after bind"), "{text}");
    let files = logger.session_files();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].workspace, "family");
    assert_eq!(files[0].path, new_path);
}

#[test]
fn writer_tracks_related_files_and_their_end() {
    let temp = tempfile::tempdir().unwrap();
    let logs_dir = temp.path().join("logs");
    let mut logger = Logger::create_at(
        &logs_dir,
        ProcessRole::Tui,
        Some("brain"),
        0,
        at(2026, 12, 6, 18, 30, 45),
        5150,
    )
    .unwrap();
    let server_path = logs_dir.join("2026-12-06T18-31-00__server__global__p6000.log");
    logger.register_related_file(SessionLogFile {
        path: server_path.clone(),
        role: ProcessRole::Server,
        workspace: "global".to_owned(),
        started_at: at(2026, 12, 6, 18, 31, 0),
        ended_at: None,
        is_current: true,
    });
    assert_eq!(logger.session_files().len(), 2);
    logger.mark_related_file_ended(&server_path, at(2026, 12, 6, 19, 0, 0));
    let files = logger.session_files();
    let server = files
        .iter()
        .find(|file| file.path == server_path)
        .expect("server entry");
    assert!(server.ended_at.is_some());
    assert!(!server.is_current);
}

#[test]
fn retention_deletes_old_logs_and_enforces_the_total_cap() {
    assert_eq!(brain::logging::retention::RETENTION_DAYS, 10);
    assert_eq!(brain::logging::retention::MAX_TOTAL_BYTES, 500 * 1024 * 1024);
    assert_eq!(brain::logging::retention::CLEANUP_INTERVAL_SECS, 6 * 60 * 60);
    assert_eq!(
        brain::logging::retention::CLI_CLEANUP_INTERVAL_SECS,
        24 * 60 * 60
    );
    let temp = tempfile::tempdir().unwrap();
    let logs_dir = temp.path().join("logs");
    std::fs::create_dir_all(&logs_dir).unwrap();
    let old = logs_dir.join("2020-01-01T00-00-00__cli__brain__p1.log");
    std::fs::write(&old, "old\n").unwrap();
    touch_old(&old, "202001010000");
    let fresh = logs_dir.join("2026-12-06T18-30-45__cli__brain__p2.log");
    std::fs::write(&fresh, "fresh\n").unwrap();

    let summary = run_cleanup(
        &logs_dir,
        SystemTime::now(),
        10 * 24 * 60 * 60,
        u64::MAX,
        None,
        &HashSet::new(),
    );
    assert_eq!(summary.deleted_files, 1, "{summary:?}");
    assert!(!old.exists());
    assert!(fresh.exists(), "recent files are protected");

    // Total cap: three old 100-byte files, cap 150, huge max age so only the
    // cap deletes, oldest first.
    let cap_dir = temp.path().join("cap-logs");
    std::fs::create_dir_all(&cap_dir).unwrap();
    let mut cap_files = Vec::new();
    for (index, stamp) in ["202001010000", "202001020000", "202001030000"]
        .iter()
        .enumerate()
    {
        let file = cap_dir.join(format!(
            "2020-01-0{}T00-00-00__cli__brain__p{}.log",
            index + 1,
            index + 10
        ));
        std::fs::write(&file, "x".repeat(100)).unwrap();
        touch_old(&file, stamp);
        cap_files.push(file);
    }
    let summary = run_cleanup(
        &cap_dir,
        SystemTime::now(),
        100 * 365 * 24 * 60 * 60,
        150,
        None,
        &HashSet::new(),
    );
    assert_eq!(summary.deleted_files, 2, "{summary:?}");
    assert!(!cap_files[0].exists());
    assert!(!cap_files[1].exists());
    assert!(cap_files[2].exists());
}

#[test]
fn retention_skips_symlinks_protected_and_recent_files() {
    let temp = tempfile::tempdir().unwrap();
    let logs_dir = temp.path().join("logs");
    std::fs::create_dir_all(&logs_dir).unwrap();
    let target = temp.path().join("target.log");
    std::fs::write(&target, "target\n").unwrap();
    let link = logs_dir.join("2020-01-01T00-00-00__cli__brain__p9.log");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let protected = logs_dir.join("2020-01-01T00-00-00__tui__brain__p8.log");
    std::fs::write(&protected, "protected\n").unwrap();
    touch_old(&protected, "202001010000");

    let protected_set: HashSet<PathBuf> = HashSet::from([protected.clone()]);
    // now is set far ahead so even the fresh symlink looks old; symlink-safe
    // deletion must still skip it.
    let summary = run_cleanup(
        &logs_dir,
        SystemTime::now() + Duration::from_secs(11 * 24 * 60 * 60),
        10 * 24 * 60 * 60,
        u64::MAX,
        None,
        &protected_set,
    );
    assert!(link.symlink_metadata().is_ok(), "symlink kept: {summary:?}");
    assert!(target.exists());
    assert!(protected.exists(), "protected active file kept");

    // A file modified moments ago survives even a zero max age.
    let recent = logs_dir.join("2026-12-06T18-30-45__cli__brain__p7.log");
    std::fs::write(&recent, "recent\n").unwrap();
    let summary = run_cleanup(
        &logs_dir,
        SystemTime::now(),
        0,
        u64::MAX,
        None,
        &HashSet::new(),
    );
    assert!(recent.exists(), "recent file kept: {summary:?}");
}

#[test]
fn retention_cleanup_is_throttled_by_the_stamp_file() {
    let temp = tempfile::tempdir().unwrap();
    let logs_dir = temp.path().join("logs");
    std::fs::create_dir_all(&logs_dir).unwrap();
    let first = run_cleanup_if_due(&logs_dir, 6 * 60 * 60, None, &HashSet::new());
    assert!(first.is_some(), "first cleanup runs");
    assert!(logs_dir.join(".last-cleanup").exists());
    let second = run_cleanup_if_due(&logs_dir, 6 * 60 * 60, None, &HashSet::new());
    assert!(second.is_none(), "second cleanup is throttled");
}

#[test]
fn oversized_server_log_rotates_into_the_logs_dir() {
    let temp = tempfile::tempdir().unwrap();
    let server_dir = temp.path().join("server");
    let logs_dir = temp.path().join("logs");
    std::fs::create_dir_all(&server_dir).unwrap();
    let server_log = server_dir.join("server.log");
    std::fs::write(&server_log, "x".repeat(200)).unwrap();
    let archived =
        rotate_server_log_if_large(&server_log, &logs_dir, 10).unwrap().expect("rotated");
    assert!(archived.starts_with(&logs_dir), "{}", archived.display());
    let name = archived
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    assert!(name.contains("__server__global__p"), "{name}");
    assert!(name.contains("__r000"), "{name}");
    assert_eq!(std::fs::read_to_string(&archived).unwrap().len(), 200);
    assert!(server_log.exists());
    assert_eq!(std::fs::metadata(&server_log).unwrap().len(), 0);
    assert!(
        rotate_server_log_if_large(&server_log, &logs_dir, 10)
            .unwrap()
            .is_none(),
        "small server log is left alone"
    );
}

#[test]
fn discover_logs_parses_sorts_and_matches_queries() {
    let temp = tempfile::tempdir().unwrap();
    let logs_dir = temp.path().join("logs");
    std::fs::create_dir_all(&logs_dir).unwrap();
    let older = logs_dir.join("2026-12-05T09-00-00__cli__brain__p111.log");
    let newer = logs_dir.join("2026-12-06T18-30-45__server__family__p1234.log");
    let unknown = logs_dir.join("random.log");
    std::fs::write(&older, "older\n").unwrap();
    std::fs::write(&newer, "newer entry\n").unwrap();
    std::fs::write(&unknown, "unknown\n").unwrap();
    std::fs::write(logs_dir.join("notes.txt"), "not a log\n").unwrap();

    let active: HashSet<PathBuf> = HashSet::from([newer.clone()]);
    let entries = discover_logs(&logs_dir, &active).unwrap();
    assert_eq!(entries.len(), 3, "{entries:?}");
    let position_of = |path: &Path| {
        entries
            .iter()
            .position(|entry| entry.path == path)
            .expect("entry discovered")
    };
    assert!(
        position_of(&newer) < position_of(&older),
        "newest parsed log sorts before the older one: {entries:?}"
    );
    let server_entry = entries
        .iter()
        .find(|entry| entry.path == newer)
        .expect("server entry")
        .clone();
    assert!(server_entry.active);
    assert!(server_entry.ended_at.is_none());
    assert_eq!(server_entry.role, ProcessRole::Server);
    assert_eq!(server_entry.workspace, "family");
    assert_eq!(server_entry.pid, Some(1234));
    assert!(server_entry.size_bytes > 0);
    let unknown_entry = entries
        .iter()
        .find(|entry| entry.path == unknown)
        .expect("unknown fallback entry");
    assert_eq!(unknown_entry.role, ProcessRole::Unknown);

    let server_entry = &server_entry;
    let today = NaiveDate::from_ymd_opt(2026, 12, 6).expect("today");
    let words = |list: &[&str]| list.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    assert!(matches_query(server_entry, &words(&[]), today));
    assert!(matches_query(server_entry, &words(&["today"]), today));
    assert!(!matches_query(server_entry, &words(&["yesterday"]), today));
    assert!(matches_query(server_entry, &words(&["2026-12-06"]), today));
    assert!(matches_query(server_entry, &words(&["SERVER", "FAMILY"]), today));
    assert!(matches_query(server_entry, &words(&["18:30"]), today));
    assert!(matches_query(server_entry, &words(&["p1234"]), today));
    assert!(matches_query(server_entry, &words(&["1234"]), today));
    assert!(!matches_query(server_entry, &words(&["server", "tui"]), today));

    let older_entry = entries
        .iter()
        .find(|entry| entry.path == older)
        .expect("older entry");
    assert!(matches_query(older_entry, &words(&["yesterday"]), today));
    assert!(older_entry.ended_at.is_some(), "finished logs carry an end");
}

#[test]
fn active_pointer_round_trips_only_for_live_pids() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let workspace_id =
        brain::workspace::WorkspaceId::parse("8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b").unwrap();
    let workspace_paths = brain::workspace::WorkspacePaths::new(home, workspace_id);
    assert_eq!(
        workspace_active_logs_path(&workspace_paths),
        workspace_paths.cache_dir().join("active-logs.json")
    );
    assert_eq!(
        runner_active_log_path(&workspace_paths),
        workspace_paths.sync_v2_dir().join("active-log.json")
    );
    let server_paths = brain::server::lifecycle::ServerPaths::from_home(home);
    assert_eq!(
        server_active_log_path(&server_paths),
        server_paths.directory().join("active-log.json")
    );

    let pointer_path = temp.path().join("active/active-logs.json");
    let started = at(2026, 12, 6, 18, 30, 45);
    let current = PathBuf::from("/logs/2026-12-06T18-30-45__tui__brain__p1.log");
    let pointer = ActiveSessionPointer {
        pid: std::process::id(),
        generation: Some("gen-1".to_owned()),
        started_at: started,
        current_path: current.clone(),
        files: vec![SessionLogFile {
            path: current,
            role: ProcessRole::Tui,
            workspace: "brain".to_owned(),
            started_at: started,
            ended_at: None,
            is_current: true,
        }],
    };
    write_active_pointer(&pointer_path, &pointer).unwrap();
    assert_eq!(read_live_active_pointer(&pointer_path), Some(pointer.clone()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&pointer_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    let mut dead = pointer;
    dead.pid = 999_999;
    write_active_pointer(&pointer_path, &dead).unwrap();
    assert_eq!(read_live_active_pointer(&pointer_path), None);

    remove_active_pointer(&pointer_path);
    assert!(!pointer_path.exists());
}

#[test]
fn error_chain_flattens_every_cause_onto_one_line() {
    let error = anyhow::anyhow!("inner\nfailure")
        .context("middle step")
        .context("outer step");
    let chain = format_error_chain(error.as_ref());
    assert!(!chain.contains('\n'), "{chain}");
    assert!(chain.contains("outer step"), "{chain}");
    assert!(chain.contains("middle step"), "{chain}");
    assert!(chain.contains("inner"), "{chain}");
    assert!(chain.contains("failure"), "{chain}");
}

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
