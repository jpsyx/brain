use super::*;
use crate::agent::{AgentKind, AgentSession, SessionScope, SessionStore};
use crate::logging::{LogInitConfig, ProcessRole};
use crate::ownership::test_support as owned;

const PRIVATE_PATH: &str = "fixture-private-workspace-identifier";
const PRIVATE_SQLITE_MESSAGE: &str = "fixture-private-sqlite-detail";

#[test]
fn maintenance_logs_reap_failures_without_disclosing_workspace_data() {
    const CHILD: &str = "BRAIN_TEST_WORKSPACE_REAP_PRIVACY_CHILD";
    const TEST: &str = concat!(
        "tui::app_ownership::worker::reap_privacy_tests::",
        "maintenance_logs_reap_failures_without_disclosing_workspace_data"
    );
    if std::env::var_os(CHILD).is_some() {
        check_maintenance_log();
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

fn check_maintenance_log() {
    let home = tempfile::tempdir().unwrap();
    let workspace = super::super::test_support::workspace(&home.path().join(PRIVATE_PATH));
    let state_db = workspace.paths().state_db();
    let mine = owned::ownership(home.path(), "brain", true, std::process::id());
    let mut work = OwnershipWork::recovered_for_test(Some(mine));
    let _logger = crate::logging::init_with(LogInitConfig {
        role: ProcessRole::Tui,
        workspace: None,
        verbose: false,
        stdout: false,
        logs_dir: Some(home.path().join("logs")),
        max_file_bytes: None,
    })
    .unwrap();

    std::fs::create_dir_all(&state_db).unwrap();
    let now = Instant::now();
    wait_for_reap_failure(&mut work, &workspace, now);
    std::fs::remove_dir(&state_db).unwrap();

    let db = crate::state::Db::open(&workspace).unwrap();
    let scope = SessionScope::new(
        AgentKind::Codex,
        workspace.id(),
        crate::actor::test_actor("pablo"),
    );
    SessionStore::register(
        &db,
        &AgentSession::new("saved").unwrap(),
        "saved-tab",
        i32::try_from(owned::ended_pid()).unwrap(),
        &scope,
    )
    .unwrap();
    let connection = rusqlite::Connection::open(&state_db).unwrap();
    connection
        .execute_batch(&format!(
            "CREATE TRIGGER reject_reap BEFORE UPDATE OF locked_pid ON brain_sessions
             WHEN NEW.locked_pid IS NULL
             BEGIN SELECT RAISE(ABORT, '{PRIVATE_SQLITE_MESSAGE}'); END;"
        ))
        .unwrap();
    wait_for_reap_failure(&mut work, &workspace, now + MAINTENANCE);

    let log = std::fs::read_to_string(crate::logging::path().unwrap()).unwrap();
    assert_eq!(
        (
            log.contains(PRIVATE_PATH),
            log.contains(PRIVATE_SQLITE_MESSAGE)
        ),
        (false, false),
        "maintenance diagnostics exposed the workspace path or SQLite error text"
    );
    assert!(log.contains(
        "locks were not freed after maintenance: could not open the workspace state database"
    ));
    assert!(log.contains(
        "locks were not freed after maintenance: could not reap the workspace session locks"
    ));
}

fn wait_for_reap_failure(
    work: &mut OwnershipWork,
    workspace: &Arc<WorkspaceContext>,
    now: Instant,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(message) = work.poll_maintenance(workspace, now, Vec::new) {
            assert!(message.contains("workspace session locks"));
            assert!(work.record_is_usable());
            return;
        }
        assert!(
            Instant::now() < deadline,
            "workspace failure was not reported"
        );
        std::thread::yield_now();
    }
}
