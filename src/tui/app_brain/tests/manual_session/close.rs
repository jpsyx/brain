use super::*;
use crate::tui::action::GlobalAction;

fn press(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    assert!(!crate::tui::event_loop::update_application(
        app,
        &Event::Key(KeyEvent::new(code, modifiers)),
    ));
}

fn rendered(app: &mut App) -> String {
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
    terminal
        .draw(|frame| crate::tui::draw::draw(frame, app))
        .unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect()
}

#[test]
fn close_picker_lists_all_admitted_kinds_in_projected_order_with_receiver_warning() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let (main_controller, _) = recording_controller(&app, true, "main");
    app.brain.install_main(main_controller);
    app.brain
        .replace_manual_transport(TransportRecording::default().transport());
    app.start_manual_session(name("Atlas"));
    let (skill_controller, _) = recording_controller(&app, true, "close-picker-skill");
    app.insert_test_skill_session(
        crate::skill_session::SkillSessionKey::DailyTriage,
        "Daily triage",
        "close-picker-skill-token",
        skill_controller,
    );
    let receiver_controller = AgentController::configured(
        app.context.command(),
        app.context.agent_kind(),
        crate::actor::test_actor("receiver"),
        TransportRecording::default().transport(),
    );
    app.brain
        .add_receiver_run(
            crate::state::ReceiverJobId::from(uuid::Uuid::new_v4()),
            "Receiver · SMS".to_owned(),
            "close-picker-receiver".to_owned(),
            receiver_controller,
        )
        .unwrap();

    app.execute_global_action(GlobalAction::CloseSession);

    let screen = rendered(&mut app);
    let main = screen.find("1. Brain").unwrap();
    let atlas = screen.find("2. Atlas").unwrap();
    let triage = screen.find("3. Daily triage").unwrap();
    let receiver = screen.find("4. Receiver · SMS").unwrap();
    assert!(screen.contains("Close a brain session"), "{screen}");
    assert!(
        !screen.contains("[not closeable]"),
        "all admitted session kinds must be closeable: {screen}"
    );
    assert!(
        screen.contains("Cancel this request and notify the sender if unanswered"),
        "receiver row must show cancellation warning: {screen}"
    );
    assert!(
        main < atlas && atlas < triage && triage < receiver,
        "{screen}"
    );
}

#[test]
fn direct_ctrl_x_from_either_pane_closes_main_and_additional_sessions() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let (main_controller, main_events) = recording_controller(&app, true, "main");
    app.brain.install_main(main_controller);
    let manual = TransportRecording::default();
    app.brain.replace_manual_transport(manual.transport());
    app.start_manual_session(name("Atlas"));

    // Active tab is Atlas; Ctrl+X from Tasks pane closes Atlas directly.
    app.shell.focus_tasks();
    press(&mut app, KeyCode::Char('x'), KeyModifiers::CONTROL);
    assert_eq!(app.brain.manual_session_rows().len(), 0);
    assert_eq!(manual.shutdowns(), 1);
    assert!(app.brain.any_panel_visible());

    // Now Main is active; Ctrl+X from Brain pane closes Main directly into reservation.
    app.shell.focus_brain();
    press(&mut app, KeyCode::Char('x'), KeyModifiers::CONTROL);
    assert!(!app.brain.any_panel_visible());
    assert_eq!(main_events.events(), vec![ControllerEvent::Shutdown]);
}

#[test]
fn selecting_closeable_rows_closes_manual_and_skill_sessions() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let manual = TransportRecording::default();
    app.brain.replace_manual_transport(manual.transport());
    app.start_manual_session(name("Atlas"));
    let (skill_controller, skill) = recording_controller(&app, true, "close-picker-skill");
    app.insert_test_skill_session(
        crate::skill_session::SkillSessionKey::DailyTriage,
        "Daily triage",
        "close-picker-skill-token",
        skill_controller,
    );

    // Preselected active tab is Daily triage (last opened).
    app.execute_global_action(GlobalAction::CloseSession);
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);

    assert!(app.overlay.is_none());
    assert_eq!(app.brain.user_session_rows().len(), 1);
    assert_eq!(skill.events(), vec![ControllerEvent::Shutdown]);

    app.execute_global_action(GlobalAction::CloseSession);
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);

    assert!(app.overlay.is_none());
    assert_eq!(app.brain.manual_session_rows().len(), 0);
    assert_eq!(manual.shutdowns(), 1);
}

#[test]
fn dead_child_esc_and_q_do_not_close_session_tab() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let (skill_controller, _) = recording_controller(&app, false, "dead-skill");
    app.insert_test_skill_session(
        crate::skill_session::SkillSessionKey::DailyTriage,
        "Daily triage",
        "dead-skill-token",
        skill_controller,
    );
    app.shell.focus_brain();

    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('q'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);

    assert_eq!(
        app.brain.user_session_rows().len(),
        1,
        "Esc/q/Ctrl+C on a dead child must not implicitly close the tab"
    );
}
