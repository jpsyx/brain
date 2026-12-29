use super::*;
use crate::ownership::{model::SessionRole, schema::Record, test_support as owned};
use std::sync::atomic::{AtomicBool, Ordering};

#[test]
fn failed_main_post_spawn_recheck_releases_after_shutdown_retry() {
    let temporary = tempfile::tempdir().unwrap();
    let home = temporary.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let workspace = make_workspace(&temporary.path().join("workspace"), &home);
    let ownership = owned::ownership(&home, "brain", true, std::process::id());
    let link = temporary.path().join("codex");
    symlink(compiled_fixture::fake_codex_bin(), &link).unwrap();
    let fail_shutdown = Arc::new(AtomicBool::new(true));
    let actor = test_actor();
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&workspace),
        AgentKind::Codex,
        link.display().to_string(),
        actor.clone(),
        Box::new(SwapDuringSpawnTransport {
            link,
            replacement: write_fake_codex_0179(temporary.path(), "changed-codex"),
            shutdown_called: Arc::new(AtomicBool::new(false)),
            fail_shutdown: Arc::clone(&fail_shutdown),
        }),
    )
    .with_ownership(Some(ownership));
    let request = LaunchRequest::from_trusted_context(
        workspace,
        actor,
        SessionPlan::fresh(AgentSession::new("main").unwrap()),
        None,
        AccessMode::Unrestricted,
    )
    .with_session_role(SessionRole::Main, "Main");

    let error = controller.launch(&request).unwrap_err();
    assert!(
        error.to_string().contains("child shutdown failed"),
        "{error}"
    );
    assert!(controller.has_pending_cleanup());
    let record = Record::open(&home, owned::BOOT).unwrap();
    assert_eq!(record.contents().unwrap().owners.len(), 1);
    assert!(controller.shutdown().is_err());
    assert_eq!(record.contents().unwrap().owners.len(), 1);

    fail_shutdown.store(false, Ordering::SeqCst);
    controller.shutdown().unwrap();
    assert!(record.contents().unwrap().owners.is_empty());
    assert!(!controller.has_pending_cleanup());
}
