use super::*;

#[test]
fn skill_launch_records_title_and_frontend_with_ownership() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir_in("/tmp").unwrap();
        let (mut app, _mine) = test_app_with_ownership(&temporary, kind);
        app.brain
            .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
        app.brain
            .replace_session_transport(TransportRecording::default().transport());
        app.open_triage_tab();
        let rows = owned_launches(&temporary);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].role, crate::ownership::model::SessionRole::Skill);
        assert_eq!(
            Some(rows[0].tab_title.as_str()),
            app.active_brain_tab_title()
        );
        assert_eq!(rows[0].frontend, kind);
        assert_eq!(rows[0].native_id.is_some(), kind != AgentKind::Codex);
    }
}
