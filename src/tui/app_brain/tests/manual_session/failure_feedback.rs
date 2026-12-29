use super::*;
use crate::main_view::MainView;
use crate::tasks::view::TaskViewOptions;
use crate::tui::overlay::Overlay;
use ratatui::{Terminal, backend::TestBackend};

fn feedback_app(temporary: &tempfile::TempDir, kind: AgentKind) -> App {
    let cli = Cli::parse_from(["tasks"]);
    test_app(temporary, TaskViewOptions::from(&cli), kind)
}

fn press(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    assert!(!crate::tui::event_loop::update_application(
        app,
        &Event::Key(KeyEvent::new(code, modifiers)),
    ));
}

fn type_text(app: &mut App, text: &str) {
    for character in text.chars() {
        press(app, KeyCode::Char(character), KeyModifiers::NONE);
    }
}

fn choose_search_command(app: &mut App, label: &str) {
    app.shell.show_main_view(MainView::BrainSearch);
    app.focus_tasks();
    press(app, KeyCode::Char('p'), KeyModifiers::CONTROL);
    assert!(matches!(app.overlay, Some(Overlay::CommandPalette(_))));
    type_text(app, label);
    press(app, KeyCode::Enter, KeyModifiers::NONE);
}

fn choose_close_session(app: &mut App) {
    choose_search_command(app, "Close a brain session");
    assert!(matches!(app.overlay, Some(Overlay::SessionClosePicker(_))));
    press(app, KeyCode::Enter, KeyModifiers::NONE);
}

fn start_session(app: &mut App) {
    choose_search_command(app, "Start new brain session");
    assert!(app.overlay.is_none());
    assert_eq!(app.brain.user_session_rows().len(), 0);
}

fn rendered(app: &mut App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal
        .draw(|frame| crate::tui::draw::draw(frame, app))
        .unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .chunks(100)
        .map(|row| {
            row.iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_search_failure(app: &mut App, operation: &str, cause: &str) {
    assert_eq!(app.shell.main_view(), MainView::BrainSearch);
    let screen = rendered(app);
    let words = screen.split_whitespace().collect::<Vec<_>>().join(" ");
    for expected in [operation, cause, "Esc dismiss error"] {
        assert!(words.contains(expected), "missing {expected}:\n{screen}");
    }
}

#[test]
fn search_launch_failure_is_rendered_and_survives_the_next_search_key() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let mut app = feedback_app(&temporary, kind);
        app.brain
            .replace_manual_transport(Box::new(FailingSpawnTransport));

        start_session(&mut app);

        assert_search_failure(&mut app, "could not start", "Show brain logs");
        press(&mut app, KeyCode::Char('z'), KeyModifiers::NONE);
        assert_search_failure(&mut app, "could not start", "Show brain logs");
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert!(!rendered(&mut app).contains("Show brain logs"));
    }
}

#[test]
fn search_persistence_failure_survives_input_before_the_first_render() {
    let temporary = tempfile::tempdir().unwrap();
    let mut app = feedback_app(&temporary, AgentKind::Claude);
    let recording = TransportRecording::default();
    app.brain.replace_manual_transport(recording.transport());
    let connection = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER fail_manual_insert BEFORE INSERT ON manual_sessions
             BEGIN SELECT RAISE(ABORT, 'injected persistence failure'); END;",
        )
        .unwrap();

    start_session(&mut app);
    press(&mut app, KeyCode::Char('z'), KeyModifiers::NONE);

    assert_search_failure(&mut app, "could not start", "Show brain logs");
    assert_eq!(recording.launch_specs().len(), 0);
    let rows: u32 = connection
        .query_row("SELECT count(*) FROM brain_sessions", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 0);
}

#[test]
fn search_close_persistence_failure_is_rendered_after_the_next_key() {
    let temporary = tempfile::tempdir().unwrap();
    let mut app = feedback_app(&temporary, AgentKind::Claude);
    app.brain
        .replace_manual_transport(TransportRecording::default().transport());
    app.start_manual_session(name("Atlas"));
    let tab = active_additional(&app);
    let connection = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER fail_manual_close BEFORE DELETE ON manual_sessions
             BEGIN SELECT RAISE(ABORT, 'injected close persistence failure'); END;",
        )
        .unwrap();

    choose_close_session(&mut app);

    assert_search_failure(
        &mut app,
        "session could not close",
        "injected close persistence failure",
    );
    press(&mut app, KeyCode::Char('z'), KeyModifiers::NONE);
    assert_search_failure(
        &mut app,
        "session could not close",
        "injected close persistence failure",
    );
    assert_eq!(app.effective_brain_tab(), Some(BrainTab::Session(tab)));
    assert_eq!(app.brain.user_session_rows().len(), 1);
    assert_eq!(
        app.services
            .manual_sessions(&interactive_scope(&app))
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn search_close_shutdown_failure_is_rendered_and_keeps_the_session() {
    let temporary = tempfile::tempdir().unwrap();
    let mut app = feedback_app(&temporary, AgentKind::Claude);
    app.brain
        .replace_manual_transport(Box::new(FailingShutdownTransport));
    app.start_manual_session(name("Atlas"));
    let tab = active_additional(&app);

    choose_close_session(&mut app);

    assert_search_failure(
        &mut app,
        "session could not close",
        "injected shutdown failure",
    );
    press(&mut app, KeyCode::Char('z'), KeyModifiers::NONE);
    assert_search_failure(
        &mut app,
        "session could not close",
        "injected shutdown failure",
    );
    assert_eq!(app.effective_brain_tab(), Some(BrainTab::Session(tab)));
    assert_eq!(
        app.active_brain_phase(),
        Some(crate::tui::state::AdmissionPhase::Closing)
    );
    let manual_id = app.brain.manual_session_id(tab).expect("manual id").clone();
    assert!(
        app.brain
            .has_retained_failed(&crate::tui::state::PendingLaunchTarget::Additional(
                manual_id.as_str().to_owned()
            ))
    );
}

#[test]
fn manual_failure_feedback_remains_visible_across_all_main_views() {
    let temporary = tempfile::tempdir().unwrap();
    let mut app = feedback_app(&temporary, AgentKind::Claude);
    app.brain
        .replace_manual_transport(Box::new(FailingSpawnTransport));
    start_session(&mut app);

    for (key, view) in [
        ('t', MainView::Tasks),
        ('l', MainView::BrainSearch),
        ('l', MainView::Logs),
    ] {
        press(&mut app, KeyCode::Char(key), KeyModifiers::CONTROL);
        assert_eq!(app.shell.main_view(), view);
        assert!(rendered(&mut app).contains("Show brain logs"));
    }
}

#[test]
fn a_pending_error_does_not_steal_escape_from_the_rename_picker() {
    let temporary = tempfile::tempdir().unwrap();
    let mut app = feedback_app(&temporary, AgentKind::Claude);
    app.brain
        .replace_manual_transport(Box::new(FailingSpawnTransport));
    start_session(&mut app);

    choose_search_command(&mut app, "Rename session");
    assert!(matches!(app.overlay, Some(Overlay::SessionRenamePicker(_))));
    assert!(rendered(&mut app).contains("Show brain logs"));
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.overlay.is_none());
    assert_search_failure(&mut app, "could not start", "Show brain logs");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(!rendered(&mut app).contains("Show brain logs"));
}

#[test]
fn an_additional_startup_exit_reports_a_persistent_error_from_search() {
    let temporary = tempfile::tempdir().unwrap();
    let mut app = feedback_app(&temporary, AgentKind::Claude);
    let _clock = test_clock(&mut app);
    let recording = TransportRecording::default();
    app.brain.replace_manual_transport(recording.transport());
    app.start_manual_session(name("Atlas"));
    app.shell.show_main_view(MainView::BrainSearch);
    app.focus_tasks();
    recording.set_alive(false);

    app.tick_manual_sessions();
    press(&mut app, KeyCode::Char('z'), KeyModifiers::NONE);

    assert_search_failure(&mut app, "unavailable", "exited during startup");
    assert_eq!(app.brain.user_session_rows().len(), 1);
}

struct FailingShutdownTransport;

impl AgentTransport for FailingShutdownTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        Ok(())
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        true
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        Err(AgentError::Transport(
            "injected shutdown failure".to_owned(),
        ))
    }
}

#[test]
fn interrupted_sync_explains_the_block_and_keeps_the_full_diagnostic_in_logs() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let mut app = feedback_app(&temporary, kind);
        let error = anyhow::Error::new(AgentError::WorkspaceSyncInterrupted(
            "cannot prepare workspace instructions and skills: receive_pending [receive]: original recovery detail".to_owned()
        )).context("outer preparation detail");
        let logs = crate::logging::capture_logs(|| app.report_manual_launch_error(&error));
        let screen = rendered(&mut app);
        assert!(screen.contains("sync did not finish"), "{screen}");
        assert!(!screen.contains("receive_pending"));
        assert!(!screen.contains("outer preparation detail"));
        assert!(
            logs.iter()
                .any(|line| line.contains("outer preparation detail")
                    && line.contains("original recovery detail"))
        );
        assert!(
            logs.iter()
                .any(|line| line.contains("brain sync --pull -w family"))
        );
    }
}

#[test]
fn async_main_launch_failure_is_recorded_and_retried_via_retry_failed_session() {
    let temporary = tempfile::tempdir().unwrap();
    let mut app = feedback_app(&temporary, AgentKind::Codex);
    app.brain
        .replace_brain_transport(Box::new(FailingSpawnTransport));

    app.restore_manual_sessions();

    assert!(
        !app.brain.main_admitted(),
        "failed async Main startup must not leave a live Main tab"
    );
    assert!(
        app.brain
            .failed_sessions()
            .entries()
            .iter()
            .any(|entry| entry.target == crate::tui::state::FailedSessionTarget::Main),
        "async Main launch failure must register Main in FailedSessionRegistry"
    );

    let repaired = TransportRecording::default();
    app.brain.replace_brain_transport(repaired.transport());
    app.retry_failed_session_command();

    assert!(
        app.brain.main_admitted(),
        "Retry failed session must launch Main once repaired"
    );
    assert_eq!(repaired.launch_specs().len(), 1);
    assert!(
        app.brain.failed_sessions().entries().is_empty(),
        "successful retry must clear Main from FailedSessionRegistry"
    );
}

#[test]
fn an_agent_that_did_not_answer_in_time_offers_a_retry_instead_of_an_install() {
    let temporary = tempfile::tempdir().unwrap();
    let mut app = feedback_app(&temporary, AgentKind::Pi);
    let error = anyhow::Error::new(AgentError::NoAnswer(AgentKind::Pi));

    app.report_manual_launch_error(&error);
    assert_eq!(
        app.status.error(),
        Some(
            "pi could not start. It is installed but did not answer in time, so this computer may be busy. Try again, or choose 'Show brain logs' for details."
        )
    );

    app.brain.failed_sessions_mut().record(
        crate::tui::state::FailedSessionTarget::Main,
        "Main",
        "Main could not start",
    );
    app.report_manual_launch_error(&error);
    assert_eq!(
        app.status.error(),
        Some(
            "pi could not start. It is installed but did not answer in time, so this computer may be busy. Choose 'Retry failed session' to try again, or 'Show brain logs' for details."
        )
    );
}

#[test]
fn ownership_privacy_keeps_pending_errors_actionable_without_logging_private_details() {
    use crate::tui::state::PendingLaunchTarget;
    for (secret, error) in [
        (
            "PRIVATE-TAB-TITLE",
            AgentError::ConversationOpen {
                workspace: "brain".to_owned(),
                title: "PRIVATE-TAB-TITLE".to_owned(),
            },
        ),
        (
            "abcde123-4567-4444-a222-012345678abc",
            AgentError::ConversationProtected {
                address: "claude abcde123-4567-4444-a222-012345678abc".to_owned(),
                restart: false,
            },
        ),
    ] {
        let temporary = tempfile::tempdir().unwrap();
        let mut app = feedback_app(&temporary, AgentKind::Claude);
        app.brain
            .schedule_pending_launch(PendingLaunchTarget::Main, move |_| Err(error))
            .unwrap();
        let logs = crate::logging::capture_logs(|| app.drain_pending_launches_for_test());
        assert!(!logs.iter().any(|line| line.contains(secret)), "{logs:?}");
        assert!(app.status.error().unwrap().contains(secret));
    }
}
