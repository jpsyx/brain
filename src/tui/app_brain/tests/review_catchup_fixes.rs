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
