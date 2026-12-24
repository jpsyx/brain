//! Task 10 App-level behavioral tests for admission-projected tabs, optional
//! selection, deferred focus/rollback, premature/closing input, and removal
//! under modal overlays.

use clap::Parser as _;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend};

use super::fixtures::{TransportRecording, test_app};
use crate::manual_session::{ManualSessionId, ManualSessionName, ManualSessionRecord};
use crate::session::AgentKind;
use crate::skill_session::SkillSessionKey;
use crate::state::ReceiverJobId;
use crate::tasks::cli::Cli;
use crate::tui::draw::draw;
use crate::tui::handlers::{handle_brain_key, handle_session_tab_key};
use crate::tui::modal_state::FlashKind;
use crate::tui::model::{BrainTab, Panel};
use crate::tui::overlay::Overlay;
use crate::tui::state::{AdmissionPhase, PendingLaunchTarget};

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

#[test]
fn empty_app_has_no_panel_no_title_no_active_index_and_renders_full_width() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);

    assert!(!app.brain.any_panel_visible());
    assert!(app.effective_brain_tab().is_none());
    assert!(app.active_brain_tab_index().is_none());
    assert!(app.active_brain_controller().is_none());
    assert!(app.active_brain_tab_title().is_none());
    assert!(app.brain.tab_titles().is_empty());

    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|frame| draw(frame, &mut app)).unwrap();
    assert!(app.shell.brain_rect().is_none());
    assert_eq!(app.shell.focus(), Panel::Tasks);

    // No-target actions are clean no-ops when zero sessions are admitted.
    app.cycle_brain_tab(true);
    assert!(!app.select_brain_tab_slot(0));
    assert!(!app.select_brain_tab(BrainTab::Main));
    app.close_active_user_session();
    app.start_new_conversation();
    assert_eq!(app.shell.focus(), Panel::Tasks);
    assert!(app.effective_brain_tab().is_none());
}

#[test]
fn sole_additional_skill_or_receiver_occupies_slot_zero() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let rec = TransportRecording::default();
    app.brain.replace_manual_transport(rec.transport());
    app.start_manual_session(ManualSessionName::parse("Atlas", &[]).unwrap());
    assert!(app.brain.any_panel_visible());
    assert_eq!(app.brain.tab_titles(), ["Atlas"]);
    assert_eq!(app.active_brain_tab_index(), Some(0));
    assert_eq!(app.active_brain_tab_title(), Some("Atlas"));
    assert!(app.select_brain_tab_slot(0));
    assert!(!app.select_brain_tab_slot(1));

    let temporary2 = tempfile::tempdir().unwrap();
    let mut app2 = test_app(&temporary2, &cli, AgentKind::Claude);
    let skill_rec = TransportRecording::default();
    let controller = app2.controller_for_transport(
        app2.brain.interactive_actor().clone(),
        skill_rec.transport(),
    );
    let skill_id = app2.insert_test_skill_session(
        SkillSessionKey::DailyTriage,
        "Daily Triage",
        "tok-skill",
        controller,
    );
    assert_eq!(app2.brain.tab_titles(), ["Daily Triage"]);
    assert_eq!(app2.effective_brain_tab(), Some(BrainTab::Session(skill_id)));
    assert_eq!(app2.active_brain_tab_index(), Some(0));

    let temporary3 = tempfile::tempdir().unwrap();
    let mut app3 = test_app(&temporary3, &cli, AgentKind::Claude);
    let rx_rec = TransportRecording::default();
    let rx_controller = app3.controller_for_transport(
        app3.brain.interactive_actor().clone(),
        rx_rec.transport(),
    );
    let old = app3.brain.projected_handles();
    let rx_id = app3
        .brain
        .add_receiver_run(
            ReceiverJobId::from(uuid::Uuid::new_v4()),
            "Receiver · SMS".to_owned(),
            "rx-inst-1".to_owned(),
            rx_controller,
        )
        .unwrap();
    app3.reconcile_brain_after_change(&old);
    assert_eq!(app3.brain.tab_titles(), ["Receiver · SMS"]);
    assert_eq!(app3.effective_brain_tab(), Some(BrainTab::Session(rx_id)));
    assert_eq!(app3.active_brain_tab_index(), Some(0));
    assert_eq!(
        app3.shell.focus(),
        Panel::Tasks,
        "background receiver insertion must not steal view focus"
    );
}

#[test]
fn starting_tab_renders_starting_blocks_premature_input_and_closing_blocks_input() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Codex);

    let record = ManualSessionRecord::additional(
        ManualSessionId::new(),
        crate::agent::AgentSession::new("pending-sess").unwrap(),
        ManualSessionName::parse("ProbeHold", &[]).unwrap(),
        1,
    );
    let (handle, _gen, newly_admitted) = app
        .admit_manual_launch(
            &crate::tui::app_manual_session::ManualLaunchTarget::Additional {
                record,
                tab_id: None,
            },
            true,
        )
        .unwrap();
    assert!(newly_admitted);
    assert_eq!(app.shell.focus(), Panel::Brain);
    assert_eq!(app.active_brain_phase(), Some(AdmissionPhase::Starting));
    assert_eq!(app.active_brain_tab_title(), Some("ProbeHold"));

    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|frame| draw(frame, &mut app)).unwrap();
    let rendered: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect();
    assert!(
        rendered.contains("Starting…"),
        "Starting tab must render Starting… indicator; buffer:\n{rendered}"
    );

    handle_session_tab_key(&mut app, &key(KeyCode::Char('a'), KeyModifiers::NONE), false);
    assert!(matches!(
        app.status.flash(),
        Some(FlashKind::Info(msg)) if msg == "Session is starting"
    ));

    app.brain.admissions_mut().mark_closing(handle).unwrap();
    app.status.clear_flash();
    handle_session_tab_key(&mut app, &key(KeyCode::Char('b'), KeyModifiers::NONE), false);
    assert!(app.status.flash().is_none());
}

#[test]
fn attached_live_codex_tab_accepts_first_input_before_ready_marker() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Codex);
    let recording = TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());
    assert!(app.open_or_focus_brain(None));
    assert_eq!(app.active_brain_phase(), Some(AdmissionPhase::Live));
    assert_eq!(app.shell.focus(), Panel::Brain);

    handle_brain_key(&mut app, &key(KeyCode::Char('x'), KeyModifiers::NONE), false);
    assert!(
        !recording.inputs().is_empty(),
        "Live Codex tab must forward first input without deadlocking on ready marker"
    );
}

#[test]
fn failed_explicit_launch_restores_previous_focus_unless_user_navigated() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);

    let main_rec = TransportRecording::default();
    app.brain.replace_brain_transport(main_rec.transport());
    assert!(app.open_or_focus_brain(None));
    app.focus_tasks();
    assert_eq!(app.shell.focus(), Panel::Tasks);
    assert_eq!(app.effective_brain_tab(), Some(BrainTab::Main));

    let rec1 = ManualSessionRecord::additional(
        ManualSessionId::new(),
        crate::agent::AgentSession::new("fail-1").unwrap(),
        ManualSessionName::parse("FailOne", &[]).unwrap(),
        1,
    );
    let target1 = PendingLaunchTarget::Additional(rec1.id.as_str().to_owned());
    app.admit_manual_launch(
        &crate::tui::app_manual_session::ManualLaunchTarget::Additional {
            record: rec1,
            tab_id: None,
        },
        true,
    )
    .unwrap();
    assert_eq!(app.shell.focus(), Panel::Brain);
    app.rollback_failed_launch_admission(&target1);
    assert_eq!(app.effective_brain_tab(), Some(BrainTab::Main));
    assert_eq!(app.shell.focus(), Panel::Tasks);

    let (_h2, _g2) = app
        .admit_skill_launch(SkillSessionKey::DailyTriage, "Daily Triage")
        .unwrap();
    assert!(app.select_brain_tab(BrainTab::Main));
    app.rollback_failed_launch_admission(&PendingLaunchTarget::Skill(
        SkillSessionKey::DailyTriage,
    ));
    assert_eq!(app.effective_brain_tab(), Some(BrainTab::Main));
    assert_eq!(app.shell.focus(), Panel::Brain);
}

#[test]
fn final_removal_clears_focus_selection_and_brain_rect_even_under_modal() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let rec = TransportRecording::default();
    app.brain.replace_manual_transport(rec.transport());
    app.start_manual_session(ManualSessionName::parse("Solo", &[]).unwrap());
    let Some(BrainTab::Session(solo_id)) = app.effective_brain_tab() else {
        panic!("expected Solo tab");
    };
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|frame| draw(frame, &mut app)).unwrap();
    assert!(app.shell.brain_rect().is_some());
    assert_eq!(app.shell.focus(), Panel::Brain);

    app.overlay = Some(Overlay::Help(crate::tui::modal_state::HelpState { scroll: 0 }));
    app.close_manual_session(solo_id);

    assert!(!app.brain.any_panel_visible());
    assert!(app.effective_brain_tab().is_none());
    assert_eq!(app.shell.focus(), Panel::Tasks);
    assert!(app.shell.brain_rect().is_none());
}

#[test]
fn reversed_attach_order_preserves_admission_generation_order() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);

    let atlas = ManualSessionRecord::additional(
        ManualSessionId::new(),
        crate::agent::AgentSession::new("atlas-sess").unwrap(),
        ManualSessionName::parse("Atlas", &[]).unwrap(),
        1,
    );
    let beacon = ManualSessionRecord::additional(
        ManualSessionId::new(),
        crate::agent::AgentSession::new("beacon-sess").unwrap(),
        ManualSessionName::parse("Beacon", &[]).unwrap(),
        2,
    );
    app.admit_manual_launch(
        &crate::tui::app_manual_session::ManualLaunchTarget::Additional {
            record: atlas.clone(),
            tab_id: None,
        },
        false,
    )
    .unwrap();
    app.admit_manual_launch(
        &crate::tui::app_manual_session::ManualLaunchTarget::Additional {
            record: beacon.clone(),
            tab_id: None,
        },
        false,
    )
    .unwrap();
    assert_eq!(app.brain.tab_titles(), ["Atlas", "Beacon"]);

    let c_beacon = app.controller_for_transport(
        app.brain.interactive_actor().clone(),
        TransportRecording::default().transport(),
    );
    let c_atlas = app.controller_for_transport(
        app.brain.interactive_actor().clone(),
        TransportRecording::default().transport(),
    );
    app.attach_additional_manual_controller(None, beacon, c_beacon, None, false)
        .unwrap();
    app.attach_additional_manual_controller(None, atlas, c_atlas, None, false)
        .unwrap();

    assert_eq!(app.brain.tab_titles(), ["Atlas", "Beacon"]);
    assert_eq!(app.shell.focus(), Panel::Tasks);
}

#[test]
fn modal_entry_supersedes_deferred_focus_even_if_closed_before_attach() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);

    let atlas = ManualSessionRecord::additional(
        ManualSessionId::new(),
        crate::agent::AgentSession::new("atlas-modal").unwrap(),
        ManualSessionName::parse("Atlas", &[]).unwrap(),
        1,
    );
    app.admit_manual_launch(
        &crate::tui::app_manual_session::ManualLaunchTarget::Additional {
            record: atlas.clone(),
            tab_id: None,
        },
        true,
    )
    .unwrap();
    // Simulate user opening Help modal (Alt+S) and closing it (Esc) without
    // any other navigation; modal entry alone must bump navigation_revision.
    let rev_before = app.shell.navigation_revision();
    let open_help = crossterm::event::Event::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('s'),
        crossterm::event::KeyModifiers::ALT,
    ));
    let _ = crate::tui::event_loop::update_application(&mut app, &open_help);
    assert!(app.overlay.is_some());
    assert!(
        app.shell.navigation_revision() > rev_before,
        "opening a modal must bump navigation_revision"
    );
    let close_help = crossterm::event::Event::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Esc,
        crossterm::event::KeyModifiers::NONE,
    ));
    let _ = crate::tui::event_loop::update_application(&mut app, &close_help);
    assert!(app.overlay.is_none());

    let c_atlas = app.controller_for_transport(
        app.brain.interactive_actor().clone(),
        TransportRecording::default().transport(),
    );
    app.attach_additional_manual_controller(None, atlas, c_atlas, None, true)
        .unwrap();

    assert_eq!(app.brain.tab_titles(), ["Atlas"]);
}
