use super::*;

#[test]
fn retention_deletes_old_logs_and_enforces_the_total_cap() {
    assert_eq!(brain::logging::retention::RETENTION_DAYS, 10);
    assert_eq!(
        brain::logging::retention::MAX_TOTAL_BYTES,
        500 * 1024 * 1024
    );
    assert_eq!(
        brain::logging::retention::CLEANUP_INTERVAL_SECS,
        6 * 60 * 60
    );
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
fn live_pointer_protects_its_old_log_from_retention() {
    let temp = tempfile::tempdir().unwrap();
    let logs_dir = temp.path().join("logs");
    std::fs::create_dir_all(&logs_dir).unwrap();
    let live_log = logs_dir.join("2026-11-20T09-00-00__tui__brain__p111.log");
    std::fs::write(&live_log, "live\n").unwrap();
    touch_old(&live_log, "202011200900");
    let dead_log = logs_dir.join("2026-11-20T09-00-00__cli__brain__p222.log");
    std::fs::write(&dead_log, "dead\n").unwrap();
    touch_old(&dead_log, "202011200900");
    let pointer_path = temp.path().join("active-logs.json");
    write_active_pointer(
        &pointer_path,
        &ActiveSessionPointer {
            pid: std::process::id(),
            generation: None,
            started_at: Local::now(),
            current_path: live_log.clone(),
            files: vec![SessionLogFile {
                path: live_log.clone(),
                role: ProcessRole::Tui,
                workspace: "brain".to_owned(),
                started_at: Local::now(),
                ended_at: None,
                is_current: false,
            }],
        },
    )
    .unwrap();
    let protected = brain::logging::index::collect_live_active_paths_from(&[pointer_path]);
    assert!(protected.contains(&live_log), "{protected:?}");
    let summary = run_cleanup(
        &logs_dir,
        SystemTime::now(),
        10 * 24 * 60 * 60,
        u64::MAX,
        None,
        &protected,
    );
    assert!(live_log.exists(), "live pointer log preserved: {summary:?}");
    assert!(
        !dead_log.exists(),
        "unprotected old log deleted: {summary:?}"
    );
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
    let archived = rotate_server_log_if_large(&server_log, &logs_dir, 10)
        .unwrap()
        .expect("rotated");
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
