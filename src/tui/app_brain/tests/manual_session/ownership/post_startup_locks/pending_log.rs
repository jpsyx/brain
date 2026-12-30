use super::*;
use crate::logging::{LogInitConfig, ProcessRole};
use crate::tui::state::FailedSessionTarget;

const SAVED_ID: &str = "6e469d3c-7b17-46ac-9d62-e014d0a6f5a9";

#[test]
fn additional_reap_failure_logs_the_role_without_the_saved_id() {
    const CHILD: &str = "BRAIN_TEST_ADDITIONAL_REAP_FAILURE_LOG_CHILD";
    const TEST: &str = concat!(
        "tui::app_brain::tests::manual_session::ownership::post_startup_locks::",
        "pending_log::additional_reap_failure_logs_the_role_without_the_saved_id"
    );
    if std::env::var_os(CHILD).is_some() {
        check_saved_additional_failure_logs();
        return;
    }
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([TEST, "--exact", "--nocapture"])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success() && stdout.contains("running 1 test"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&child.stderr)
    );
}

fn check_saved_additional_failure_logs() {
    let logs = tempfile::tempdir().unwrap();
    let _logger = crate::logging::init_with(LogInitConfig {
        role: ProcessRole::Tui,
        workspace: None,
        verbose: false,
        stdout: false,
        logs_dir: Some(logs.path().to_path_buf()),
        max_file_bytes: None,
    })
    .unwrap();

    let results = AgentKind::ALL.map(check_failed_retry);
    let leaked: Vec<_> = results
        .iter()
        .filter_map(|(kind, diagnostic)| diagnostic.contains(SAVED_ID).then_some(kind))
        .collect();
    assert!(
        leaked.is_empty(),
        "pending launch diagnostics exposed the full saved ID for {leaked:?}"
    );
    for (kind, diagnostic) in results {
        assert!(
            diagnostic.contains("pending launch failed target=additional generation=")
                && diagnostic.contains("Brain could not check the workspace session locks"),
            "{kind:?}: {diagnostic}"
        );
    }
}

fn check_failed_retry(kind: AgentKind) -> (AgentKind, String) {
    let saved = super::super::super::restoration::saved_record(SAVED_ID, TARGET, "Saved tab", 1);
    let mut fixture = Fixture::with_saved(kind, &saved);
    fixture.agent.take();
    failures::reject_stale_lock_update(&fixture.app);
    let (dir, _claude) = fixture.history(TARGET);
    let _codex = (kind == AgentKind::Codex)
        .then(|| crate::agent::override_codex_sessions_dir_for_test(&dir));
    let _pi =
        (kind == AgentKind::Pi).then(|| crate::agent::override_pi_sessions_dir_for_test(&dir));
    let recording = TransportRecording::default();
    fixture
        .app
        .brain
        .replace_brain_transport(recording.transport());
    fixture
        .app
        .brain
        .replace_manual_transport(recording.transport());
    let failed_target = FailedSessionTarget::Additional(saved.id.clone());
    fixture.app.brain.failed_sessions_mut().record(
        failed_target.clone(),
        saved.name.as_str(),
        "Session could not start",
    );

    let log_path = crate::logging::path().unwrap();
    let before = std::fs::read_to_string(&log_path).unwrap();
    fixture.app.retry_failed_session_command();
    assert!(recording.launch_specs().is_empty(), "{kind:?}");
    assert!(
        fixture
            .app
            .status
            .error()
            .is_some_and(|text| text.contains("Brain could not check the workspace session locks")),
        "{kind:?}: {:?}",
        fixture.app.status.error()
    );
    assert!(
        fixture
            .app
            .brain
            .failed_sessions()
            .entries()
            .iter()
            .any(|entry| entry.target == failed_target),
        "{kind:?}: retry must retain the exact saved target"
    );
    assert!(
        crate::ownership::schema::Record::open(&fixture.mine.home().path, owned::BOOT)
            .unwrap()
            .launch("old-launch")
            .unwrap()
            .is_none(),
        "{kind:?}: machine preparation must have cleared the old launch"
    );
    fixture.assert_control();

    let log = std::fs::read_to_string(log_path).unwrap();
    let attempt = log.strip_prefix(&before).unwrap();
    assert!(!attempt.contains(fixture.app.context.state_db_path().to_str().unwrap()));
    assert!(!attempt.contains(failures::SQLITE_REJECTION));
    let reap_diagnostic = attempt
        .lines()
        .find(|line| {
            line.contains("locks were not freed before reopening a saved session: could not reap the workspace session locks")
        })
        .expect("workspace reaper diagnostic");
    let mut diagnostics = attempt
        .lines()
        .filter(|line| line.contains("pending launch failed"));
    let diagnostic = diagnostics.next().expect("pending launch diagnostic");
    assert!(diagnostics.next().is_none(), "{kind:?}: {attempt}");
    let workspace_root = fixture.app.context.workspace().root().to_str().unwrap();
    assert!(!reap_diagnostic.contains(workspace_root));
    assert!(!diagnostic.contains(workspace_root));
    (kind, diagnostic.to_owned())
}
