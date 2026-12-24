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
fn group_a_b3_close_skill_session_reports_failed_shutdown_to_the_user() {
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
    let tab_id = app.insert_test_skill_session(key, "Daily Triage", "tok-close-report", controller);

    app.close_skill_session(tab_id);

    assert!(
        app.status
            .error()
            .is_some_and(|error| error.contains("session could not close")),
        "a skill close whose shutdown fails must tell the user, got {:?}",
        app.status.error()
    );
    assert!(
        app.brain
            .has_retained_failed(&crate::tui::state::PendingLaunchTarget::Skill(key)),
        "the unstopped controller stays retained after the report"
    );
}

#[test]
fn group_a_b3_failed_skill_close_does_not_log_a_successful_close() {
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
    let tab_id = app.insert_test_skill_session(key, "Daily Triage", "tok-close-log", controller);

    let logs = crate::logging::capture_logs(|| {
        app.close_skill_session(tab_id);
    });

    assert!(
        !logs.iter().any(|line| line == "skill session tab closed"),
        "a failed skill close must not log a successful close, got {logs:?}"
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
    for start_on_brain in [false, true] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);

        // Admit and attach an active Main tab so active tab preservation is verified.
        let main_transport = TransportRecording::default();
        app.brain.replace_brain_transport(main_transport.transport());
        assert!(app.open_or_focus_brain(None));
        assert_eq!(app.effective_brain_tab(), Some(BrainTab::Main));
        if start_on_brain {
            assert_eq!(app.shell.focus(), Panel::Brain);
        } else {
            app.focus_tasks();
            assert_eq!(app.shell.focus(), Panel::Tasks);
        }

        // Open a modal overlay while focus is on the expected panel.
        let initial_focus = app.shell.focus();
        app.execute_command(crate::tui::palette::Command::Global(
            crate::tui::action::GlobalAction::ShowShortcuts,
        ));
        assert!(app.overlay.is_some());

        // Queue a deferred skill start and drive the real tick_skill_sessions() ->
        // open_skill_session_with_focus(..., false) -> admit_skill_launch_with_focus(..., false)
        // -> finish_prepared_skill_launch -> attach_skill_controller(..., false) pipeline.
        let spec = SkillSessionSpec {
            key: SkillSessionKey::DailyTriage,
            title: "Daily triage".to_owned(),
            command_label: "Run daily triage".to_owned(),
            prompt: "/daily-triage".to_owned(),
        };
        app.brain.defer_skill_start(&spec);
        let skill_transport = TransportRecording::default();
        app.brain
            .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
        app.brain
            .replace_session_transport(skill_transport.transport());

        app.tick_skill_sessions();

        assert!(
            app.brain.has_skill_session(spec.key),
            "start_on_brain={start_on_brain}: deferred skill auto-start must launch and attach the skill tab"
        );
        assert_eq!(
            skill_transport.launch_specs().len(),
            1,
            "start_on_brain={start_on_brain}: deferred skill must spawn exactly once"
        );
        assert_eq!(
            app.shell.focus(),
            initial_focus,
            "start_on_brain={start_on_brain}: deferred skill auto-start must NEVER steal focus"
        );
        assert_eq!(
            app.effective_brain_tab(),
            Some(BrainTab::Main),
            "start_on_brain={start_on_brain}: deferred skill auto-start must preserve the active brain tab"
        );
        assert!(
            app.overlay.is_some(),
            "start_on_brain={start_on_brain}: deferred skill auto-start must preserve an open modal overlay"
        );
    }
}
