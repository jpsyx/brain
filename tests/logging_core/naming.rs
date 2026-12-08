use super::*;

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
