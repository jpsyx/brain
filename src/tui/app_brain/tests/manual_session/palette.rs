use super::*;
use crate::main_view::MainView;
use crate::skill_session::SkillSessionKey;
use crate::tui::action::GlobalAction;
use crate::tui::overlay::{Overlay, close_overlay};

fn key(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    assert!(!crate::tui::event_loop::update_application(
        app,
        &Event::Key(KeyEvent::new(code, modifiers))
    ));
}

fn open_palette(app: &mut App, view: MainView) {
    close_overlay(&mut app.overlay);
    app.shell.show_main_view(view);
    app.focus_tasks();
    key(app, KeyCode::Char('p'), KeyModifiers::CONTROL);
}

fn palette_rows(app: &App) -> Vec<(String, GlobalAction, Option<&'static str>)> {
    let Some(Overlay::CommandPalette(palette)) = app.overlay.as_ref() else {
        panic!("expected the command palette");
    };
    palette
        .rows()
        .iter()
        .filter_map(|row| match row.action {
            crate::tui::palette::Command::Global(action) => {
                Some((row.label.clone(), action, row.shortcut))
            }
            _ => None,
        })
        .collect()
}

fn choose(app: &mut App, label: &str) {
    for character in label.chars() {
        key(app, KeyCode::Char(character), KeyModifiers::NONE);
    }
    key(app, KeyCode::Enter, KeyModifiers::NONE);
}

#[test]
fn runtime_palettes_receive_identical_user_tabs_and_exclude_receiver_rows() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    app.brain
        .replace_manual_transport(TransportRecording::default().transport());
    app.start_manual_session(name("Atlas"));
    let atlas = active_additional(&app);
    let (controller, _) = recording_controller(&app, true, "skill");
    let triage = app.insert_test_skill_session(
        SkillSessionKey::DailyTriage,
        "Daily triage",
        "palette-skill-token",
        controller,
    );
    let receiver = TransportRecording::default();
    let controller = AgentController::configured(
        app.context.command(),
        app.context.agent_kind(),
        crate::actor::test_actor("receiver"),
        receiver.transport(),
    );
    let receiver_id = app
        .brain
        .add_receiver_run(
            crate::state::ReceiverJobId::from(uuid::Uuid::new_v4()),
            "Receiver · SMS".into(),
            "palette-receiver".into(),
            controller,
        )
        .unwrap();
    for view in [MainView::Tasks, MainView::BrainSearch] {
        open_palette(&mut app, view);
        let rows = palette_rows(&app);
        for (label, action, shortcut) in [
            (
                "Start new brain session",
                GlobalAction::StartManualSession,
                None,
            ),
            ("Rename session", GlobalAction::RenameSession, None),
            (
                "Close a brain session",
                GlobalAction::CloseSession,
                Some("^X"),
            ),
            (
                "Retry failed session",
                GlobalAction::RetryFailedSession,
                Some("↵ stopped tab"),
            ),
            (
                "Clear a stuck session",
                GlobalAction::ClearStuckSession,
                None,
            ),
            ("Focus Main", GlobalAction::ShowMainBrainSession, Some("⌥1")),
            (
                "Show Atlas session",
                GlobalAction::ShowSessionTab(atlas),
                Some("⌥2"),
            ),
            (
                "Show Daily triage session",
                GlobalAction::ShowSessionTab(triage),
                Some("⌥3"),
            ),
        ] {
            assert!(
                rows.contains(&(label.to_owned(), action, shortcut)),
                "{rows:?}"
            );
        }
        assert!(
            rows.iter().any(
                |(label, _, shortcut)| label == "Show Receiver · SMS session"
                    && *shortcut == Some("⌥4")
            ),
            "palette must list open receiver tabs with runtime slot hints: {rows:?}"
        );
        assert!(
            rows.iter()
                .all(|(label, _, _)| label != "Close Brain session" && label != "Close brain")
        );
        assert!(
            rows.iter()
                .any(|(_, action, _)| *action == GlobalAction::MessageBrain)
        );
        assert!(
            !rows.iter().any(|(_, action, _)| *action
                == GlobalAction::RunSkillSession(SkillSessionKey::DailyTriage))
        );
    }
    close_overlay(&mut app.overlay);
    app.execute_global_action(GlobalAction::CloseSession);
    for _ in 0..3 {
        key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    }
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.overlay.is_none());
    let _ = (receiver, receiver_id);
}

#[test]
fn both_palette_start_rows_launch_a_workspace_named_session_without_a_modal() {
    for view in [MainView::Tasks, MainView::BrainSearch] {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.brain
            .replace_brain_transport(TransportRecording::default().transport());
        assert!(app.open_or_focus_brain(None));
        app.brain
            .replace_manual_transport(TransportRecording::default().transport());
        app.start_manual_session(name("Atlas"));
        open_palette(&mut app, view);
        choose(&mut app, "Message brain");
        assert_eq!(app.effective_brain_tab(), Some(BrainTab::Main));
        assert!(app.overlay.is_none());
        open_palette(&mut app, view);
        app.brain
            .replace_manual_transport(TransportRecording::default().transport());
        choose(&mut app, "Start new brain session");
        assert!(app.overlay.is_none());
        let title = app.active_brain_tab_title().unwrap();
        let suffix = title.strip_prefix("family-").unwrap();
        assert_eq!(suffix.len(), 3);
        assert!(suffix.bytes().all(|byte| byte.is_ascii_lowercase()));
    }
}

#[test]
fn stable_palette_show_actions_survive_a_neighbor_closing() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.brain
        .replace_manual_transport(TransportRecording::default().transport());
    app.start_manual_session(name("Atlas"));
    let atlas = active_additional(&app);
    let (controller, recording) = recording_controller(&app, true, "skill");
    let skill = app.insert_test_skill_session(
        SkillSessionKey::DailyTriage,
        "Daily triage",
        "stable-palette-skill",
        controller,
    );
    app.close_user_session(atlas);
    app.execute_global_action(GlobalAction::ShowSessionTab(skill));
    assert_eq!(app.effective_brain_tab(), Some(BrainTab::Session(skill)));
    assert_eq!(app.active_brain_tab_title(), Some("Daily triage"));
    app.execute_global_action(GlobalAction::CloseSession);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(recording.events(), [ControllerEvent::Shutdown]);
    assert_eq!(app.effective_brain_tab(), None);
    app.close_user_session(atlas);
    assert_eq!(app.brain.user_session_rows().len(), 0);
}

#[test]
fn log_exports_are_available_from_every_main_view_without_a_target() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    for view in [MainView::Tasks, MainView::BrainSearch, MainView::Logs] {
        open_palette(&mut app, view);
        let rows = palette_rows(&app);
        for label in [
            "Open brain logs as text file",
            "Copy recent brain logs to clipboard",
        ] {
            assert!(rows.iter().any(|row| row.0 == label), "missing {label}");
        }
    }
}

#[test]
fn log_path_and_log_search_rows_are_available_from_every_main_view() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    for view in [MainView::Tasks, MainView::BrainSearch, MainView::Logs] {
        open_palette(&mut app, view);
        let rows = palette_rows(&app);
        for (label, action) in [
            ("Copy current log path", GlobalAction::CopyCurrentLogPath),
            ("Search brain logs", GlobalAction::SearchBrainLogs),
        ] {
            assert!(
                rows.contains(&(label.to_owned(), action, None)),
                "missing {label} in {view:?}: {rows:?}"
            );
        }
    }
}

#[test]
fn copy_current_log_path_opens_the_log_path_modal_and_esc_closes_it() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.execute_global_action(GlobalAction::CopyCurrentLogPath);
    assert!(matches!(app.overlay, Some(Overlay::LogPath(_))));
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.overlay.is_none());
}

#[test]
fn search_brain_logs_letters_edit_the_filter_and_esc_closes_it() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.execute_global_action(GlobalAction::SearchBrainLogs);
    assert!(matches!(app.overlay, Some(Overlay::LogSearch(_))));
    // Plain c/o/v type into the filter instead of copying/opening/viewing.
    for character in ['c', 'o', 'v'] {
        key(&mut app, KeyCode::Char(character), KeyModifiers::NONE);
    }
    let Some(Overlay::LogSearch(state)) = app.overlay.as_ref() else {
        panic!("expected the log search modal to stay open");
    };
    assert_eq!(state.query(), "cov");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.overlay.is_none());
}

#[test]
fn cycling_into_the_logs_view_loads_the_current_log() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.shell.show_main_view(MainView::Tasks);
    app.focus_tasks();
    assert!(app.shell.logs_view().is_none());
    key(&mut app, KeyCode::Char('l'), KeyModifiers::CONTROL);
    assert_eq!(app.shell.main_view(), MainView::BrainSearch);
    key(&mut app, KeyCode::Char('l'), KeyModifiers::CONTROL);
    assert_eq!(app.shell.main_view(), MainView::Logs);
    assert!(
        app.shell.logs_view().is_some(),
        "cycling into Logs must load the current log instead of rendering blank"
    );
}
