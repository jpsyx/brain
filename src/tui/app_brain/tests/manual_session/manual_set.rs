use super::*;
use crate::tui::action::GlobalAction;

#[test]
fn preserve_all_manual_sessions_keeps_saved_records_and_leaves_skills_untouched() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);

    // Open Main + Atlas + a Skill tab.
    let (main_controller, main_events) = recording_controller(&app, true, "main");
    app.brain.install_main(main_controller);
    let manual = TransportRecording::default();
    app.brain.replace_manual_transport(manual.transport());
    app.start_manual_session(name("Atlas"));
    let (skill_controller, skill_events) = recording_controller(&app, true, "keep-skill");
    app.insert_test_skill_session(
        crate::skill_session::SkillSessionKey::DailyTriage,
        "Daily triage",
        "keep-skill-token",
        skill_controller,
    );

    assert!(app.brain.has_open_manual_sessions());
    let scope = interactive_scope(&app);
    assert_eq!(app.services.manual_sessions(&scope).unwrap().len(), 1);

    // Bulk preserve-close: shuts down Main + Atlas, keeps Atlas saved in SQLite,
    // and leaves Daily triage running untouched.
    app.execute_global_action(GlobalAction::ToggleManualSessions);
    assert!(!app.brain.has_open_manual_sessions());
    assert_eq!(main_events.events(), vec![ControllerEvent::Shutdown]);
    assert_eq!(manual.shutdowns(), 1);
    assert!(skill_events.events().is_empty());
    assert_eq!(
        app.services.manual_sessions(&scope).unwrap().len(),
        1,
        "preserve-close must keep saved manual session records intact"
    );
    assert_eq!(app.brain.projected_handles().len(), 1);

    // Bulk restore: reopens Main and Atlas in order and focuses Main.
    let restore_main = TransportRecording::default();
    let restore_atlas = TransportRecording::default();
    app.brain.replace_brain_transport(restore_main.transport());
    app.brain
        .replace_manual_transport(restore_atlas.transport());
    app.execute_global_action(GlobalAction::ToggleManualSessions);
    assert!(app.brain.main_admitted());
    assert_eq!(app.brain.manual_session_rows().len(), 1);
    assert_eq!(
        app.effective_brain_tab(),
        Some(crate::tui::model::BrainTab::Main)
    );
}
