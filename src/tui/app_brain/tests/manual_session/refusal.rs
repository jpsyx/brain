use std::os::unix::fs::PermissionsExt as _;

use super::ownership::recovery::tick_until;
use super::*;
mod parity;
mod publication;
mod worker;
use crate::ownership::model::SessionRole;
use crate::tui::state::{AdmissionPhase, StoppedNote};
use ratatui::{Terminal, backend::TestBackend};

const REFUSED: &str = "This conversation is already open in family-2, tab other tab.";

struct Refused {
    temporary: tempfile::TempDir,
    app: App,
    /// Keeps the other TUI's claim.
    _other: crate::ownership::lease::LaunchLease,
}

/// A TUI beside another one that has the conversation `held` open.
fn beside_an_owner(kind: AgentKind) -> Refused {
    beside_an_owner_with_title(kind, "other tab")
}

fn beside_an_owner_with_title(kind: AgentKind, title: &str) -> Refused {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (app, _ownership) = test_app_with_ownership(&temporary, kind);
    let other = crate::ownership::test_support::ownership(
        &temporary.path().join("ownership-home"),
        "family-2",
        true,
        std::process::id(),
    );
    let mut identity = crate::ownership::test_support::identity("other", "held", SessionRole::Main);
    identity.frontend = kind;
    identity.tab_title = title.to_owned();
    let claim = other.claim(identity).unwrap();
    Refused {
        temporary,
        app,
        _other: claim,
    }
}

/// What the start hook writes when `tab` switches to `held`.
fn refuse(app: &App, tab: BrainTab) {
    let launch = app
        .brain
        .watched_launches()
        .into_iter()
        .find_map(|(found, launch)| (found == tab).then_some(launch))
        .unwrap();
    let path = launch.lifecycle_dir.join("binding-refused.json");
    let text = serde_json::json!({
        "launch_nonce": launch.nonce, "session_id": "held", "reason": "conflict",
    });
    std::fs::write(&path, text.to_string()).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

fn note(app: &App, tab: BrainTab) -> Option<StoppedNote> {
    let entry = app.brain.admissions().find_by_tab(tab)?;
    (entry.phase == AdmissionPhase::Stopped).then(|| entry.note.clone().unwrap())
}

fn screen(app: &mut App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal
        .draw(|frame| crate::tui::draw::draw(frame, app))
        .unwrap();
    let cells = &terminal.backend().buffer().content;
    let rows: Vec<String> = cells
        .chunks(120)
        .map(|row| row.iter().map(ratatui::buffer::Cell::symbol).collect())
        .collect();
    rows.join("\n")
}

fn press(app: &mut App, code: KeyCode) {
    let key = Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
    assert!(!crate::tui::event_loop::update_application(app, &key));
}

#[test]
fn a_refused_additional_tab_stops_says_why_and_reopens_its_conversation() {
    let mut refused = beside_an_owner_with_title(AgentKind::Claude, "other\ttab");
    let app = &mut refused.app;
    let first = TransportRecording::default();
    app.brain.replace_manual_transport(first.transport());
    app.start_manual_session(name("Taxes"));
    let id = active_additional(app);
    let tab = BrainTab::Session(id);
    let saved = app
        .services
        .manual_sessions(&interactive_scope(app))
        .unwrap();
    let session = saved[0].agent_session.as_str().to_owned();
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &session);

    refuse(app, tab);
    tick_until(app, |app| note(app, tab).is_some());
    assert_eq!(first.shutdowns(), 1);
    assert_eq!(app.effective_brain_tab(), Some(tab));
    assert!(app.active_brain_controller().is_none());
    let shown = screen(app);
    let words = shown
        .split_whitespace()
        .filter(|word| *word != "│")
        .collect::<Vec<_>>()
        .join(" ");
    for expected in [
        "already open in family-2, tab other tab.",
        "Enter reopen",
        "^X close",
    ] {
        assert!(words.contains(expected), "missing {expected}:\n{shown}");
    }
    // Only the other TUI's launch is left in the record.
    assert_eq!(owned_launches(&refused.temporary).len(), 1);
    // Typing goes nowhere.
    press(app, KeyCode::Char('x'));
    assert!(note(app, tab).is_some());

    let second = TransportRecording::default();
    app.brain.replace_manual_transport(second.transport());
    press(app, KeyCode::Enter);
    assert_eq!(app.brain.active_phase(tab), Some(AdmissionPhase::Live));
    assert!(second.launch_specs()[0].command.contains(&session));
    assert_eq!(
        app.services
            .manual_sessions(&interactive_scope(app))
            .unwrap(),
        saved
    );
}

#[test]
fn a_refused_main_reopens_its_conversation_from_the_palette() {
    let mut refused = beside_an_owner(AgentKind::Claude);
    let app = &mut refused.app;
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let bound = app
        .services
        .locked_session_for_instance(app.brain.instance(), &interactive_scope(app))
        .unwrap();
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &bound);

    refuse(app, BrainTab::Main);
    tick_until(app, |app| note(app, BrainTab::Main).is_some());
    assert_eq!(
        note(app, BrainTab::Main).unwrap().text,
        format!("{REFUSED} Press Enter to reopen the previous conversation, or Ctrl+X to close.")
    );
    app.focus_tasks();
    let second = TransportRecording::default();
    app.brain.replace_brain_transport(second.transport());
    app.retry_failed_session_command();
    assert_eq!(
        app.brain.active_phase(BrainTab::Main),
        Some(AdmissionPhase::Live)
    );
    assert!(second.launch_specs()[0].command.contains(&bound));
}

#[test]
fn a_stopped_tab_closes_like_any_other_and_a_quit_frees_the_rest() {
    let mut refused = beside_an_owner(AgentKind::Claude);
    let app = &mut refused.app;
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let mut tabs = vec![BrainTab::Main];
    for title in ["Taxes", "Garden"] {
        app.brain
            .replace_manual_transport(TransportRecording::default().transport());
        app.start_manual_session(name(title));
        tabs.push(BrainTab::Session(active_additional(app)));
    }
    for tab in &tabs {
        refuse(app, *tab);
    }
    tick_until(app, |app| tabs.iter().all(|tab| note(app, *tab).is_some()));

    app.select_brain_tab(tabs[1]);
    ctrl_x(app);
    assert_eq!(app.brain.admissions().find_by_tab(tabs[1]), None);
    assert!(app.status.error().is_none());
    let titles: Vec<_> = app
        .services
        .manual_sessions(&interactive_scope(app))
        .unwrap()
        .into_iter()
        .map(|record| record.name.as_str().to_owned())
        .collect();
    assert_eq!(titles, ["Brain", "Garden"]);
    app.release_manual_session_locks().unwrap();
}

#[test]
fn a_refused_skill_tab_only_offers_to_close() {
    for kind in AgentKind::ALL {
        let mut refused = beside_an_owner(kind);
        let app = &mut refused.app;
        app.brain
            .replace_session_transport(TransportRecording::default().transport());
        app.brain
            .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
        app.open_triage_tab();
        let tab = app.effective_brain_tab().unwrap();
        refuse(app, tab);
        tick_until(app, |app| note(app, tab).is_some());
        assert_eq!(
            note(app, tab).unwrap(),
            StoppedNote {
                text: format!("{REFUSED} Press Ctrl+X to close."),
                reopens: false,
            }
        );
        press(app, KeyCode::Enter);
        assert!(note(app, tab).is_some());
        ctrl_x(app);
        assert_eq!(app.brain.admissions().find_by_tab(tab), None);
    }
}

#[test]
fn an_agent_that_does_not_stop_keeps_closing_and_then_shows_why() {
    let mut refused = beside_an_owner(AgentKind::Claude);
    let app = &mut refused.app;
    let recording = TransportRecording::default();
    recording.fail_next_shutdown("still running");
    app.brain.replace_manual_transport(recording.transport());
    app.start_manual_session(name("Taxes"));
    let tab = BrainTab::Session(active_additional(app));
    refuse(app, tab);
    tick_until(app, |app| {
        app.brain.active_phase(tab) != Some(AdmissionPhase::Live)
    });
    // The retry of retained controllers finishes the stop.
    tick_until(app, |app| note(app, tab).is_some());
    assert_eq!(recording.shutdowns(), 2);
}

#[test]
fn a_refused_receiver_run_ends_like_any_other_exit() {
    use super::super::receiver_durable_support::{accept_email_job, accept_sms_job};
    for kind in AgentKind::ALL {
        for accept in [accept_email_job, accept_sms_job] {
            let mut refused = beside_an_owner(kind);
            let app = &mut refused.app;
            app.receiver.record_intent(true);
            let db = Db::open(app.context.workspace()).unwrap();
            accept(app, &db, "hello", 100);
            let recording = TransportRecording::default();
            app.brain.replace_receiver_transport(recording.transport());
            app.tick_receiver();
            let tab = BrainTab::Session(app.brain.receiver_run_observations()[0].id);
            refuse(app, tab);
            tick_until(app, |app| {
                app.brain
                    .receiver_run_observations()
                    .iter()
                    .any(|tab| tab.exited)
            });
            assert_eq!(recording.shutdowns(), 1);
            assert_eq!(note(app, tab), None);
            assert!(app.brain.receiver_run_observations()[0].exited);
        }
    }
}

fn malformed_reopen_config(app: &mut App) {
    let mut config = app.context.config().clone();
    config.access_mode = crate::access::AccessMode::WorkspaceOnly;
    app.context = app.context.replacing_config(config);
    std::fs::write(
        app.context.workspace().root().join(".config/config.json"),
        r#"{"access_mode":"workspace_only","allowed_skills":"todo"}"#,
    )
    .unwrap();
}

fn repair_reopen_config(app: &App) {
    std::fs::write(
        app.context.workspace().root().join(".config/config.json"),
        r#"{"access_mode":"workspace_only","allowed_skills":[]}"#,
    )
    .unwrap();
}

#[test]
fn stopped_additional_sync_failure_registers_retry_and_preserves_conversation() {
    let mut refused = beside_an_owner(AgentKind::Claude);
    let app = &mut refused.app;
    app.brain
        .replace_manual_transport(TransportRecording::default().transport());
    app.start_manual_session(name("Taxes"));
    let tab = BrainTab::Session(active_additional(app));
    let saved = app
        .services
        .manual_sessions(&interactive_scope(app))
        .unwrap();
    let session = saved[0].agent_session.as_str().to_owned();
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &session);
    refuse(app, tab);
    tick_until(app, |app| note(app, tab).is_some());
    malformed_reopen_config(app);
    press(app, KeyCode::Enter);
    assert!(app.brain.admissions().find_by_tab(tab).is_none());
    assert_eq!(app.brain.failed_sessions().entries().len(), 1);
    assert_eq!(
        app.services
            .manual_sessions(&interactive_scope(app))
            .unwrap(),
        saved
    );
    repair_reopen_config(app);
    let recording = TransportRecording::default();
    app.brain.replace_manual_transport(recording.transport());
    app.retry_failed_session_command();
    assert!(recording.launch_specs()[0].command.contains(&session));
    assert!(app.brain.failed_sessions().entries().is_empty());
}

#[test]
fn stopped_main_sync_failure_registers_retry_and_preserves_conversation() {
    let mut refused = beside_an_owner(AgentKind::Claude);
    let app = &mut refused.app;
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let session = app
        .services
        .locked_session_for_instance(app.brain.instance(), &interactive_scope(app))
        .unwrap();
    let saved = app
        .services
        .manual_sessions(&interactive_scope(app))
        .unwrap();
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &session);
    refuse(app, BrainTab::Main);
    tick_until(app, |app| note(app, BrainTab::Main).is_some());
    malformed_reopen_config(app);
    press(app, KeyCode::Enter);
    assert!(app.brain.admissions().find_by_tab(BrainTab::Main).is_none());
    assert_eq!(app.brain.failed_sessions().entries().len(), 1);
    assert_eq!(
        app.services
            .manual_sessions(&interactive_scope(app))
            .unwrap(),
        saved
    );
    repair_reopen_config(app);
    let recording = TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());
    app.retry_failed_session_command();
    assert!(recording.launch_specs()[0].command.contains(&session));
    assert!(app.brain.failed_sessions().entries().is_empty());
}
