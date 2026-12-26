use super::*;

#[test]
fn d42_codex_that_is_too_old_is_rejected_by_controller_availability_and_launch() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(&root, &home);
    let actor = test_actor();

    // Build a functional fake codex binary that reports 0.177.0, below the minimum,
    // while still answering `app-server` inventory calls.
    let script = tmp.path().join("fake_codex_0177.sh");
    fs::write(
        &script,
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "codex-cli 0.177.0"
  exit 0
fi
if [ "$1" = "app-server" ]; then
  exec sh -c 'while IFS= read -r line; do
    case "$line" in
      *\"initialize\"*) printf "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"userAgent\":\"fake\"}}\n" ;;
      *\"hooks/list\"*) printf "{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"hooks\":[]}}\n" ;;
    esac
  done'
fi
exit 0
"#,
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let fake_codex = compiled_fixture::wrap_script(tmp.path(), "fake-codex-0177", &script, &[]);

    let transport = RecordingTransport::default();
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Codex,
        fake_codex.display().to_string(),
        actor.clone(),
        Box::new(transport.clone()),
    );

    let avail_err = controller
        .ensure_available()
        .expect_err("Codex 0.177.0 must be rejected by controller.ensure_available()");
    assert!(
        avail_err.to_string().contains("0.178.0"),
        "expected the minimum build 0.178.0 in error, got: {avail_err}"
    );

    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("codex-d42-red-1").unwrap()),
        None,
        AccessMode::Unrestricted,
    );
    let launch_err = controller
        .launch(&request)
        .expect_err("Codex 0.177.0 must be rejected before launch");
    assert!(
        launch_err.to_string().contains("0.178.0"),
        "expected the minimum build 0.178.0 in launch error, got: {launch_err}"
    );
    assert!(
        transport.0.lock().unwrap().is_empty(),
        "a too-old Codex must never reach transport.spawn()"
    );
}
