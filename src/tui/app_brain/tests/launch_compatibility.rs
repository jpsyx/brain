use super::*;
use std::os::unix::fs::PermissionsExt as _;

#[test]
fn d42_manual_launch_error_surfaces_supported_codex_remedy_in_banner() {
    let tmp = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = fixtures::test_app(&tmp, &cli, AgentKind::Codex);
    let err = anyhow::Error::new(AgentError::Frontend(
        "Codex is incompatible: version 0.179.0 is not supported; expected codex-cli 0.178.0."
            .to_owned(),
    ));
    app.report_manual_launch_error(&err);
    let banner = app.status.error().expect("error banner populated");
    assert!(
        banner.contains("0.178.0"),
        "banner must surface supported build remedy, got: {banner}"
    );
    assert!(
        banner.contains("0.179.0"),
        "banner must surface observed unsupported version, got: {banner}"
    );
}

#[test]
fn d42_resume_candidate_exists_rejects_unsupported_codex_build() {
    let tmp = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let app = fixtures::test_app(&tmp, &cli, AgentKind::Codex);
    let script = tmp.path().join("bad-codex.sh");
    std::fs::write(&script, "#!/bin/sh\necho 'codex-cli 0.179.0'\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let bad_bin =
        crate::agent::compiled_fixture::wrap_script(tmp.path(), "bad-codex", &script, &[]);

    let recording = fixtures::TransportRecording::default();
    let controller = AgentController::for_workspace_with_command(
        Arc::clone(&app.context.command().workspace),
        AgentKind::Codex,
        bad_bin.display().to_string(),
        app.context.command().actor.clone(),
        recording.transport(),
    );
    let session = AgentSession::new("codex-saved-1").unwrap();
    let err = controller
        .resume_candidate_exists(&session)
        .expect_err("resume_candidate_exists must reject unsupported Codex 0.179.0");
    assert!(
        err.to_string().contains("0.178.0"),
        "expected 0.178.0 in error, got: {err}"
    );
}

#[test]
fn d42_app_manual_launch_rejects_unsupported_codex_with_remedy_and_zero_spawn() {
    let tmp = tempfile::tempdir().unwrap();
    let script = tmp.path().join("bad-codex-app.sh");
    std::fs::write(&script, "#!/bin/sh\necho 'codex-cli 0.179.0'\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let bad_bin =
        crate::agent::compiled_fixture::wrap_script(tmp.path(), "bad-codex-app", &script, &[]);

    let cli = Cli::parse_from(["tasks"]);
    let mut app = fixtures::test_app_with_agent_command(
        &tmp,
        &cli,
        AgentKind::Codex,
        &bad_bin.display().to_string(),
    );
    let recording = fixtures::TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());

    assert!(
        !app.open_or_focus_brain(None),
        "Main launch must fail against unsupported Codex 0.179.0"
    );
    assert!(
        recording.launch_specs().is_empty(),
        "unsupported Codex must never reach transport.spawn()"
    );
    let banner = app
        .status
        .error()
        .expect("error banner must surface unsupported Codex remedy");
    assert!(
        banner.contains("0.178.0"),
        "error banner must name supported codex-cli 0.178.0, got: {banner}"
    );
}
