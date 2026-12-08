use super::*;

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
        logger.write_message(&format!("event {index} {}", "payload ".repeat(6)));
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
    assert!(
        first_text.contains(&format!("logging rotating next={second_name}")),
        "the footer names the exact resolved segment: {first_text}"
    );
    let second_text = std::fs::read_to_string(&files[1].path).unwrap();
    assert!(second_text.contains("logging continued"), "{second_text}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let dir_mode = std::fs::metadata(&logs_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        let file_mode = std::fs::metadata(&files[0].path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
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
    let logger =
        Logger::create_at(&logs_dir, ProcessRole::Tui, Some("brain"), 0, started, 4242).unwrap();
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
    assert!(
        !old_path.exists(),
        "renamed away from {}",
        old_path.display()
    );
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
fn companion_file_never_steals_is_current_from_the_owning_logger() {
    let temp = tempfile::tempdir().unwrap();
    let logs_dir = temp.path().join("logs");
    let mut logger = Logger::create_at(
        &logs_dir,
        ProcessRole::Tui,
        Some("brain"),
        256,
        at(2026, 12, 6, 18, 30, 45),
        4243,
    )
    .unwrap();
    let server_path = logs_dir.join("2026-12-06T18-31-00__server__global__p6001.log");
    logger.register_related_file(SessionLogFile {
        path: server_path.clone(),
        role: ProcessRole::Server,
        workspace: "global".to_owned(),
        started_at: at(2026, 12, 6, 18, 31, 0),
        ended_at: None,
        is_current: true,
    });
    for index in 0..12 {
        logger.write_message(&format!("event {index} {}", "payload ".repeat(6)));
    }
    let files = logger.session_files();
    let current: Vec<&SessionLogFile> = files.iter().filter(|file| file.is_current).collect();
    assert_eq!(current.len(), 1, "exactly one current file: {files:?}");
    assert_eq!(current[0].path, *logger.current_path());
    assert_ne!(current[0].path, server_path);
}
