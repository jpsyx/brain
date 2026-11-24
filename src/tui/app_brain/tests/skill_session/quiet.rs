//! Plan unit M5.6: skill sessions of a workspace on protocol 2 never queue
//! behind the legacy sync, which holds its lock for the whole test.
use super::*;
use crate::sync::v2::quiet::testing::{bind_v2, hold_legacy_sync};

fn inject_skill_session_transport(app: &mut App, transport: Box<dyn crate::agent::AgentTransport>) {
    app.brain
        .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
    app.brain.replace_session_transport(transport);
}

#[test]
fn pending_skill_sessions_start_at_once() {
    let cli = Cli::parse_from(["tasks"]);
    let temporary = tempfile::tempdir().expect("temporary directory");
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let _v2 = bind_v2(app.context.workspace());
    let _legacy = hold_legacy_sync(app.context.workspace());
    let recording = TransportRecording::default();

    inject_skill_session_transport(&mut app, recording.transport());
    app.run_triage();
    assert!(
        app.brain.has_skill_session(SkillSessionKey::DailyTriage),
        "daily triage starts without waiting"
    );
    assert_eq!(recording.launch_specs().len(), 1);

    // A start queued earlier, while the workspace was still on the legacy
    // protocol, starts on the next tick.
    let configured = serde_json::json!([{
        "title": "Email triage",
        "prompt": "/email-triage",
        "command_label": "Run email triage",
    }]);
    app.set_test_configured_skill_sessions(configured);
    let queued = app
        .available_skill_sessions()
        .into_iter()
        .find(|spec| spec.key == SkillSessionKey::Custom(0))
        .expect("the configured session");
    app.brain.defer_skill_start(&queued);
    inject_skill_session_transport(&mut app, recording.transport());
    app.tick_skill_sessions();
    assert!(app.brain.has_skill_session(SkillSessionKey::Custom(0)));
    assert_eq!(recording.launch_specs().len(), 2);
}
