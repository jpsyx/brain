use super::*;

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
    assert!(matches_query(
        server_entry,
        &words(&["SERVER", "FAMILY"]),
        today
    ));
    assert!(matches_query(server_entry, &words(&["18:30"]), today));
    assert!(matches_query(server_entry, &words(&["p1234"]), today));
    assert!(matches_query(server_entry, &words(&["1234"]), today));
    assert!(!matches_query(
        server_entry,
        &words(&["server", "tui"]),
        today
    ));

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
    assert_eq!(
        read_live_active_pointer(&pointer_path),
        Some(pointer.clone())
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&pointer_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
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
