use super::*;

use crate::agent::ChildExitObservation;
use crate::skill_session::{SkillSessionKey, SkillSessionSpec};
use crate::tui::app_brain::launch::arrival::{ExitedPanel, ResumeRefusals};

#[test]
fn group_a_b1_post_submission_exit_never_auto_retries_fresh() {
    let mut refusals = ResumeRefusals::default();
    let now = std::time::Instant::now();
    refusals.arm(Some("saved-session-1".to_owned()), now);
    refusals.mark_submission_sent();

    let outcome = refusals.observe(
        ChildExitObservation::Exited { success: false },
        now + std::time::Duration::from_millis(50),
    );
    assert_eq!(
        outcome,
        Some(ExitedPanel::StartupFailed),
        "early exit AFTER submission must stay closed (StartupFailed), never RetryFresh"
    );
}

#[test]
fn group_a_b1_ambiguous_zero_exit_never_auto_retries_fresh() {
    let mut refusals = ResumeRefusals::default();
    let now = std::time::Instant::now();
    refusals.arm(Some("saved-session-2".to_owned()), now);

    let outcome = refusals.observe(
        ChildExitObservation::Exited { success: true },
        now + std::time::Duration::from_millis(50),
    );
    assert_eq!(
        outcome,
        Some(ExitedPanel::Close),
        "clean exit without failure evidence must close cleanly, never RetryFresh"
    );
}

#[test]
fn group_b_b4_waiting_skill_ids_are_monotonic_and_checked() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);

    let spec_a = SkillSessionSpec {
        key: SkillSessionKey::DailyTriage,
        title: "Daily Triage".to_owned(),
        command_label: "Run daily triage".to_owned(),
        prompt: "triage".to_owned(),
    };
    let id_a = app.brain.defer_skill_start(&spec_a);
    // Deduplicating the same key returns the same waiting ID.
    assert_eq!(app.brain.defer_skill_start(&spec_a), id_a);

    let spec_b = SkillSessionSpec {
        key: SkillSessionKey::Custom(0),
        title: "Weekly Review".to_owned(),
        command_label: "Run weekly review".to_owned(),
        prompt: "review".to_owned(),
    };
    let id_b = app.brain.defer_skill_start(&spec_b);
    assert_ne!(id_a, id_b);

    // Remove A; B's checked ID must still match B, and re-canceling A must NOT hit B.
    assert!(app.brain.remove_pending_skill_by_id(id_a));
    assert!(!app.brain.remove_pending_skill_by_id(id_a));
    assert!(app.brain.has_pending_skill_key(SkillSessionKey::Custom(0)));
    assert!(app.brain.remove_pending_skill_by_id(id_b));
    assert!(!app.brain.has_pending_skill_starts());
}

#[test]
fn group_a_b3_close_skill_session_retains_failed_shutdown_controller() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);

    let transport = TransportRecording::default();
    transport.fail_next_shutdown("simulated stuck skill child");
    let controller = AgentController::for_workspace_with_command(
        std::sync::Arc::new(app.context.workspace().clone()),
        AgentKind::Claude,
        "claude".to_owned(),
        email_actor(),
        transport.transport(),
    );
    let key = SkillSessionKey::DailyTriage;
    let tab_id = app.insert_test_skill_session(key, "Daily Triage", "tok-close-retain", controller);

    app.close_skill_session(tab_id);

    assert!(
        app.brain
            .has_retained_failed(&crate::tui::state::PendingLaunchTarget::Skill(key)),
        "close_skill_session must retain unstopped controller when shutdown() fails"
    );
}

#[test]
fn group_a_b1_unproven_early_nonzero_exit_stays_startup_failed() {
    let mut refusals = ResumeRefusals::default();
    let now = std::time::Instant::now();
    refusals.arm(Some("saved-session-unproven".to_owned()), now);

    let outcome = refusals.observe(
        ChildExitObservation::Exited { success: false },
        now + std::time::Duration::from_millis(50),
    );
    assert_eq!(
        outcome,
        Some(ExitedPanel::StartupFailed),
        "early non-zero exit without independent refusal proof must stay closed (StartupFailed), never RetryFresh"
    );
}

#[test]
fn group_a_b2_failed_main_shutdown_retains_closing_and_excludes_unstopped_lock_release() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);

    let transport = TransportRecording::default();
    transport.fail_next_shutdown("simulated stuck main child");
    let controller = AgentController::for_workspace_with_command(
        std::sync::Arc::new(app.context.workspace().clone()),
        AgentKind::Claude,
        "claude".to_owned(),
        email_actor(),
        transport.transport(),
    );
    let handle = app
        .brain
        .admissions_mut()
        .admit_main("Main")
        .expect("admit main");
    let _ = app.brain.admissions_mut().mark_live(handle);
    app.brain.set_main_controller_for_test(controller);

    app.retire_main_session(crate::tui::app_manual_session::MainRetireReason::ExplicitClose);

    assert!(
        app.brain.is_main_closing(),
        "Main must remain in AdmissionPhase::Closing when shutdown fails"
    );
    assert!(
        app.brain
            .has_retained_failed(&crate::tui::state::PendingLaunchTarget::Main),
        "unstopped Main controller must be retained for retry"
    );
    assert!(
        !app.brain
            .owned_manual_session_ids()
            .contains(app.brain.main_manual_session_id()),
        "owned_manual_session_ids must NOT release SQLite lock for an unstopped Main child"
    );
}

#[test]
fn group_a_b3_closing_starting_skill_retires_live_signal_slot() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);

    let key = SkillSessionKey::DailyTriage;
    let handle = app
        .brain
        .admissions_mut()
        .admit_session(
            crate::tui::state::AdmissionKind::Skill(key),
            "Daily Triage",
        )
        .expect("admit starting skill");
    let crate::tui::model::BrainTab::Session(tab_id) = handle.tab else {
        panic!("expected session tab");
    };
    let token = "tok-starting-retire";
    let cap = app.context.server_local_capability_id();
    crate::skill_session::signal::register_slot(
        app.context.workspace(),
        token,
        handle.generation,
        &cap,
    )
    .expect("register slot");
    app.brain
        .record_pending_skill_token(key, token.to_owned());

    app.close_skill_session(tab_id);

    let outcome = crate::skill_session::signal::record_done_authorized(
        app.context.workspace(),
        token,
        Some(&cap),
        &[],
    )
    .expect("record_done_authorized");
    assert_eq!(
        outcome,
        crate::skill_session::signal::PublishOutcome::Ignored,
        "closing a Starting skill tab must retire its registered live .slot file"
    );
}

#[test]
fn group_a_b2_failed_additional_shutdown_skips_lock_release() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);

    let transport = TransportRecording::default();
    transport.fail_next_shutdown("simulated stuck additional child");
    let controller = AgentController::for_workspace_with_command(
        std::sync::Arc::new(app.context.workspace().clone()),
        AgentKind::Claude,
        "claude".to_owned(),
        email_actor(),
        transport.transport(),
    );
    let manual_id = crate::manual_session::ManualSessionId::new();
    let handle = app
        .brain
        .admissions_mut()
        .admit_session(
            crate::tui::state::AdmissionKind::Manual(manual_id.clone()),
            "Atlas",
        )
        .expect("admit additional");
    let crate::tui::model::BrainTab::Session(tab_id) = handle.tab else {
        panic!("expected session tab");
    };
    let record = crate::manual_session::ManualSessionRecord {
        id: manual_id.clone(),
        role: crate::manual_session::ManualSessionRole::Additional,
        name: crate::manual_session::ManualSessionName::parse("Atlas", &[]).expect("name"),
        position: 1,
        agent_session: crate::agent::AgentSession::new("atlas-sess").expect("session"),
    };
    app.brain.attach_manual_session(
        tab_id,
        handle,
        record,
        controller,
        None,
    );

    let errs = app.shutdown_agent_controllers();
    assert!(
        !errs.is_empty(),
        "failed Additional shutdown must be reported by shutdown_agent_controllers"
    );
    assert!(
        !app.brain.owned_manual_session_ids().contains(&manual_id),
        "owned_manual_session_ids must NOT include an Additional session whose child failed shutdown"
    );
}

#[test]
fn group_a_b3_shutdown_retires_live_skill_slot() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);

    let transport = TransportRecording::default();
    let controller = AgentController::for_workspace_with_command(
        std::sync::Arc::new(app.context.workspace().clone()),
        AgentKind::Claude,
        "claude".to_owned(),
        email_actor(),
        transport.transport(),
    );
    let key = SkillSessionKey::DailyTriage;
    let token = "tok-live-shutdown-retire";
    let cap = app.context.server_local_capability_id();
    crate::skill_session::signal::register_slot(app.context.workspace(), token, 1, &cap)
        .expect("register slot");
    let _tab_id = app.insert_test_skill_session(key, "Daily Triage", token, controller);

    let _ = app.shutdown_agent_controllers();

    let outcome = crate::skill_session::signal::record_done_authorized(
        app.context.workspace(),
        token,
        Some(&cap),
        &[],
    )
    .expect("record_done_authorized");
    assert_eq!(
        outcome,
        crate::skill_session::signal::PublishOutcome::Ignored,
        "orderly shutdown must retire live skill .slot files on disk"
    );
}

#[test]
fn group_a_b3_deferred_skill_autostart_preserves_focus_and_overlay() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);

    // Keep focus on the main tasks view and open an overlay modal.
    let initial_focus = app.shell.focus();
    app.execute_command(crate::tui::palette::Command::Global(
        crate::tui::action::GlobalAction::ShowShortcuts,
    ));
    assert!(app.overlay.is_some());

    let transport = TransportRecording::default();
    let controller = AgentController::for_workspace_with_command(
        std::sync::Arc::new(app.context.workspace().clone()),
        AgentKind::Claude,
        "claude".to_owned(),
        email_actor(),
        transport.transport(),
    );
    let key = SkillSessionKey::DailyTriage;
    let _ = app
        .brain
        .admissions_mut()
        .admit_session(crate::tui::state::AdmissionKind::Skill(key), "Daily Triage")
        .expect("admit skill");

    app.attach_skill_controller(
        key,
        "Daily Triage".to_owned(),
        "tok-deferred-focus".to_owned(),
        controller,
        false,
    )
    .expect("attach deferred skill");

    assert_eq!(
        app.shell.focus(),
        initial_focus,
        "deferred skill auto-start (focus=false) must NEVER steal focus from the main view"
    );
    assert!(
        app.overlay.is_some(),
        "deferred skill auto-start must preserve an open modal overlay"
    );
}
