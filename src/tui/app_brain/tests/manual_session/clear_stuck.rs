use super::ownership::recovery::tick_until;
use super::*;
use crate::ownership::model::SessionRole;
use crate::ownership::release::{Reason, StuckSession, Target};
use crate::ownership::test_support as owned;
use crate::tui::action::GlobalAction;
use crate::tui::handlers::handle_stuck_session_picker_key;
use crate::tui::modal_state::FlashKind;
use crate::tui::overlay::Overlay;
use crate::tui::palette::Command;

fn flash(app: &App) -> &str {
    match app.status.flash() {
        Some(FlashKind::Info(text) | FlashKind::Error(text)) => text,
        _ => "",
    }
}

#[test]
fn with_nothing_stuck_it_says_so() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, _ownership) = test_app_with_ownership(&temporary, AgentKind::Codex);
    app.execute_command(Command::Global(GlobalAction::ClearStuckSession));
    tick_until(&mut app, |app| flash(app) == "No stuck sessions.");
    assert!(app.overlay.is_none());
}

#[test]
fn the_chosen_session_is_stopped_and_cleared() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, _ownership) = test_app_with_ownership(&temporary, AgentKind::Codex);
    let home = temporary.path().join("ownership-home");
    let mut lease = owned::ended(&home, "family-2")
        .claim(owned::identity("one", "held", SessionRole::Main))
        .unwrap();
    let agent = owned::Guarded::start(&home, &mut lease, "one");

    app.execute_command(Command::Global(GlobalAction::ClearStuckSession));
    tick_until(&mut app, |app| {
        matches!(app.overlay, Some(Overlay::StuckSessionPicker(_)))
    });
    // Nothing is stopped before a choice, and Esc chooses nothing.
    handle_stuck_session_picker_key(&mut app, &KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.overlay.is_none());
    assert!(agent.is_running());

    app.execute_command(Command::Global(GlobalAction::ClearStuckSession));
    tick_until(&mut app, |app| {
        matches!(app.overlay, Some(Overlay::StuckSessionPicker(_)))
    });
    let Some(Overlay::StuckSessionPicker(picker)) = &app.overlay else {
        unreachable!()
    };
    let rows = picker.numbered_entries();
    assert_eq!(rows.len(), 1);
    assert!(
        rows[0]
            .0
            .contains("family-2 · codex held · still running, choosing it stops it")
    );
    handle_stuck_session_picker_key(&mut app, &KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    tick_until(&mut app, |app| {
        flash(app) == "Cleared. The conversation can be opened again."
    });
    assert!(!agent.is_running());
}

#[test]
fn an_agent_that_turned_out_to_run_is_listed_again_instead_of_stopped() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, ownership) = test_app_with_ownership(&temporary, AgentKind::Codex);
    let home = temporary.path().join("ownership-home");
    let mut lease = owned::ended(&home, "family-2")
        .claim(owned::identity("one", "held", SessionRole::Main))
        .unwrap();
    let agent = owned::Guarded::start(&home, &mut lease, "one");
    let mut listed = ownership.home().stuck().unwrap().remove(0);
    listed.reason = Reason::Unknown;

    app.clear_stuck_session(listed);
    tick_until(&mut app, |app| {
        matches!(app.overlay, Some(Overlay::StuckSessionPicker(_)))
    });
    assert!(agent.is_running());
}

#[test]
fn a_refusal_stays_on_screen_in_full_and_a_lost_record_is_told() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, ownership) = test_app_with_ownership(&temporary, AgentKind::Codex);
    let home = temporary.path().join("ownership-home");
    owned::ended(&home, "family-2")
        .claim(owned::identity("one", "held", SessionRole::Main))
        .unwrap()
        .mark_spawning()
        .unwrap();
    app.clear_stuck_session(ownership.home().stuck().unwrap().remove(0));
    tick_until(&mut app, |app| app.status.error().is_some());
    assert!(
        app.status
            .error()
            .is_some_and(|text| text.contains("Restart this computer")),
        "{:?}",
        app.status.error()
    );
    assert!(app.status.dismiss_error());

    std::fs::remove_file(&ownership.record_file().path).unwrap();
    app.execute_command(Command::Global(GlobalAction::ClearStuckSession));
    let lost = crate::ownership::schema::RecordError::Lost.to_string();
    tick_until(&mut app, |app| app.status.error() == Some(lost.as_str()));
    assert!(app.overlay.is_none());
}

#[test]
fn a_result_does_not_replace_an_open_window() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, _ownership) = test_app_with_ownership(&temporary, AgentKind::Codex);
    let home = temporary.path().join("ownership-home");
    let mut lease = owned::ended(&home, "family-2")
        .claim(owned::identity("one", "held", SessionRole::Main))
        .unwrap();
    let _agent = owned::Guarded::start(&home, &mut lease, "one");
    app.execute_command(Command::Global(GlobalAction::ClearStuckSession));
    app.execute_command(Command::Global(GlobalAction::ShowShortcuts));
    tick_until(&mut app, |app| flash(app).starts_with("Close this window"));
    assert!(matches!(app.overlay, Some(Overlay::Help(_))));
}

#[test]
fn a_session_opened_meanwhile_is_named_on_screen_and_not_in_the_log() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, _ownership) = test_app_with_ownership(&temporary, AgentKind::Codex);
    let home = temporary.path().join("ownership-home");
    let _lease = owned::ownership(&home, "family-2", true, std::process::id())
        .claim(owned::identity("private", "held", SessionRole::Main))
        .unwrap();
    app.clear_stuck_session(StuckSession {
        target: Target::parse(AgentKind::Codex, "held"),
        workspace: "family-2".to_owned(),
        address: "codex held".to_owned(),
        reason: Reason::AgentRunning,
    });
    let logs = crate::logging::capture_logs(|| {
        tick_until(&mut app, |app| app.status.error().is_some());
    });
    assert_eq!(
        app.status.error(),
        Some("This conversation is open in family-2, tab private tab. Close it there.")
    );
    assert!(
        !logs.iter().any(|line| line.contains("private tab")),
        "{logs:?}"
    );
}

fn rendered(app: &mut App) -> String {
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    terminal
        .draw(|frame| crate::tui::draw::draw(frame, app))
        .unwrap();
    let cells = &terminal.backend().buffer().content;
    cells
        .chunks(80)
        .map(|row| {
            row.iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn every_row_and_a_refusal_fit_eighty_columns() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, _ownership) = test_app_with_ownership(&temporary, AgentKind::Codex);
    let states = [
        (Reason::AgentRunning, "still running, choosing it stops it"),
        (
            Reason::ProcessesRemain,
            "some processes may still be running",
        ),
        (
            Reason::Unidentified,
            "a process that may be its agent is running",
        ),
        (Reason::RestartNeeded, "needs a restart of this computer"),
        (Reason::Unknown, "may still be running"),
    ];
    let id = "0199b3f0-7e11-7d02-9a4b-1c2d3e4f5a6b";
    let sessions = states
        .iter()
        .map(|(reason, _)| StuckSession {
            target: Target::parse(AgentKind::Codex, id),
            workspace: "family-2".to_owned(),
            address: format!("codex {id}"),
            reason: *reason,
        })
        .collect();
    app.overlay = Some(Overlay::StuckSessionPicker(
        crate::tui::palette::StuckSessionPicker::new(sessions),
    ));
    let screen = rendered(&mut app);
    for (index, (_, state)) in states.iter().enumerate() {
        let row = format!("{}. family-2 · codex 0199b3f0 · {state}", index + 1);
        assert!(screen.contains(&row), "missing {row} in\n{screen}");
    }

    app.overlay = None;
    app.show_clear_step(crate::tui::app_ownership::ClearStep::Done(
        crate::ownership::release::Released::NeedsRestart,
    ));
    let screen = rendered(&mut app);
    assert!(
        screen.contains("computer to clear it."),
        "the remedy is cut off in\n{screen}"
    );
}
