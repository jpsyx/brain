use std::time::{Duration, Instant};

use super::*;
use crate::agent::{AgentError, AgentTransport, InputSequence, LaunchSpec, compiled_fixture};
use crate::manual_session::ManualSessionId;
use crate::skill_session::{SkillSessionKey, SkillSessionSpec};
use crate::tasks::view::TaskViewOptions;
use crate::tui::modal_state::FlashKind;
use crate::tui::state::{FailedSessionTarget, PendingLaunchOutcome, PendingLaunchTarget};

fn retry_app(temporary: &tempfile::TempDir, kind: AgentKind) -> App {
    let cli = Cli::parse_from(["tasks"]);
    test_app(temporary, TaskViewOptions::from(&cli), kind)
}

struct FailingSpawnAndShutdownTransport;

impl AgentTransport for FailingSpawnAndShutdownTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        Err(AgentError::Transport("injected spawn failure".to_owned()))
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
fn fresh_additional_spawn_and_prepare_failures_do_not_record_or_mask_main_retry() {
    let temporary = tempfile::tempdir().unwrap();
    let mut app = retry_app(&temporary, AgentKind::Codex);
    app.brain
        .replace_brain_transport(Box::new(FailingSpawnTransport));
    assert!(!app.open_or_focus_brain(None));
    assert_eq!(
        app.brain
            .failed_sessions()
            .entries()
            .iter()
            .map(|entry| entry.target.clone())
            .collect::<Vec<_>>(),
        vec![FailedSessionTarget::Main],
    );

    // 1. Fresh Additional failing at spawn_prepared (rolled back cleanly) must NOT record.
    app.brain
        .replace_manual_transport(Box::new(FailingSpawnTransport));
    app.start_manual_session(name("GhostSpawn"));
    assert_eq!(
        app.brain
            .failed_sessions()
            .entries()
            .iter()
            .map(|entry| entry.target.clone())
            .collect::<Vec<_>>(),
        vec![FailedSessionTarget::Main],
        "rolled-back fresh Additional must not pollute FailedSessionRegistry or sit behind Main"
    );

    // 2. Fresh Additional failing at spawn_prepared AND shutdown (retained FreshAdditional)
    //    must ALSO NOT record an unretryable ghost Additional entry.
    app.brain
        .replace_manual_transport(Box::new(FailingSpawnAndShutdownTransport));
    app.start_manual_session(name("GhostRetained"));
    assert_eq!(
        app.brain
            .failed_sessions()
            .entries()
            .iter()
            .map(|entry| entry.target.clone())
            .collect::<Vec<_>>(),
        vec![FailedSessionTarget::Main],
        "retained-cleanup fresh Additional must not pollute FailedSessionRegistry"
    );

    // 3. Fresh Additional failing during background worker prepare_launch must NOT record.
    let missing = temporary.path().join("missing-codex-bin");
    let prep_cli = Cli::parse_from(["tasks"]);
    let mut prep_app = test_app_with_agent_command(
        &temporary,
        TaskViewOptions::from(&prep_cli),
        AgentKind::Codex,
        &missing.display().to_string(),
    );
    prep_app.start_manual_session(name("GhostPrepare"));
    assert!(
        prep_app.brain.failed_sessions().entries().is_empty(),
        "unsaved fresh Additional prepare_launch failure must not record in FailedSessionRegistry"
    );

    // 4. Repair Main and invoke Retry failed session: Main MUST launch rather than hitting
    //    "That failed session is no longer retryable." from a ghost Additional entry.
    let repaired_main = TransportRecording::default();
    app.brain.replace_brain_transport(repaired_main.transport());
    app.retry_failed_session_command();

    assert!(
        app.brain.main_admitted(),
        "Main retry must succeed instead of being masked by an unsaved fresh Additional"
    );
    assert_eq!(repaired_main.launch_specs().len(), 1);
    assert!(app.brain.failed_sessions().entries().is_empty());
}

#[test]
fn deleted_saved_additional_is_pruned_before_selecting_retry_target() {
    let temporary = tempfile::tempdir().unwrap();
    let mut app = retry_app(&temporary, AgentKind::Claude);
    app.brain
        .replace_brain_transport(Box::new(FailingSpawnTransport));
    assert!(!app.open_or_focus_brain(None));

    // Simulate a previously recorded Additional whose SQLite row was subsequently deleted.
    let stale_id = ManualSessionId::new();
    app.brain.failed_sessions_mut().record(
        FailedSessionTarget::Additional(stale_id),
        "DeletedTab",
        "Session could not start",
    );

    let repaired_main = TransportRecording::default();
    app.brain.replace_brain_transport(repaired_main.transport());
    app.retry_failed_session_command();

    assert!(
        app.brain.main_admitted(),
        "deleted Additional row must be pruned so the earlier valid Main entry retries cleanly"
    );
    assert_eq!(repaired_main.launch_specs().len(), 1);
    assert!(app.brain.failed_sessions().entries().is_empty());
}

#[test]
fn worker_prepare_launch_error_records_and_retries_main() {
    let temporary = tempfile::tempdir().unwrap();
    let missing = temporary.path().join("nonexistent-claude");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app_with_agent_command(
        &temporary,
        TaskViewOptions::from(&cli),
        AgentKind::Claude,
        &missing.display().to_string(),
    );

    assert!(!app.open_or_focus_brain(None));
    assert!(!app.brain.main_admitted());
    assert!(
        app.brain
            .failed_sessions()
            .entries()
            .iter()
            .any(|entry| entry.target == FailedSessionTarget::Main),
        "worker prepare_launch Err must record Main in FailedSessionRegistry"
    );

    let fake_claude = compiled_fixture::fake_claude_bin();
    app.context = app
        .context
        .replacing_agent_command_for_test(&fake_claude.display().to_string());
    let repaired = TransportRecording::default();
    app.brain.replace_brain_transport(repaired.transport());
    app.retry_failed_session_command();

    assert!(app.brain.main_admitted());
    assert_eq!(repaired.launch_specs().len(), 1);
    assert!(app.brain.failed_sessions().entries().is_empty());
}

#[test]
fn saved_additional_async_failure_records_title_retries_and_clears_on_success() {
    let temporary = tempfile::tempdir().unwrap();
    let mut app = retry_app(&temporary, AgentKind::Claude);
    let main_ok = TransportRecording::default();
    app.brain.replace_brain_transport(main_ok.transport());
    assert!(app.open_or_focus_brain(None));

    let atlas_ok = TransportRecording::default();
    app.brain.replace_manual_transport(atlas_ok.transport());
    app.start_manual_session(name("Atlas"));
    let atlas_tab = active_additional(&app);
    let atlas_id = app.brain.manual_session_id(atlas_tab).unwrap().clone();

    app.preserve_all_manual_sessions();
    assert!(!app.brain.any_panel_visible());

    // Restore: Main succeeds while saved Additional "Atlas" fails async spawn.
    let main_restore = TransportRecording::default();
    app.brain.replace_brain_transport(main_restore.transport());
    app.brain
        .replace_manual_transport(Box::new(FailingSpawnTransport));
    app.restore_all_manual_sessions();

    assert!(app.brain.main_admitted());
    let entries = app.brain.failed_sessions().entries().to_vec();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].target,
        FailedSessionTarget::Additional(atlas_id.clone())
    );
    assert_eq!(entries[0].title, "Atlas");

    let atlas_retry = TransportRecording::default();
    app.brain.replace_manual_transport(atlas_retry.transport());
    app.retry_failed_session_command();

    assert!(
        app.brain
            .manual_session_observations()
            .iter()
            .any(|row| row.manual_session_id == atlas_id),
        "Retry failed session must relaunch saved Additional Atlas"
    );
    assert_eq!(atlas_retry.launch_specs().len(), 1);
    assert!(app.brain.failed_sessions().entries().is_empty());
}

#[test]
fn async_skill_failure_records_retries_with_new_token_clears_and_excludes_sync_busy() {
    let temporary = tempfile::tempdir().unwrap();
    let mut app = retry_app(&temporary, AgentKind::Claude);
    app.set_test_configured_skill_sessions(serde_json::json!([{
        "title": "Email triage",
        "prompt": "/email-triage",
        "command_label": "Run email triage",
    }]));
    let skill_key = SkillSessionKey::Custom(0);

    // 1. Async spawn failure records Skill in FailedSessionRegistry.
    app.brain
        .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
    app.brain
        .replace_session_transport(Box::new(FailingSpawnTransport));
    app.run_skill_session(skill_key);
    assert!(!app.brain.has_skill_session(skill_key));
    let failed_entries = app.brain.failed_sessions().entries().to_vec();
    assert_eq!(failed_entries.len(), 1);
    assert_eq!(
        failed_entries[0].target,
        FailedSessionTarget::Skill(skill_key)
    );
    assert_eq!(failed_entries[0].title, "Email triage");

    // 2. Retry failed session opens the skill with a fresh token and clears registry.
    let retry_rec = TransportRecording::default();
    app.brain
        .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
    app.brain.replace_session_transport(retry_rec.transport());
    app.retry_failed_session_command();

    assert!(app.brain.has_skill_session(skill_key));
    let token_after_retry = app
        .brain
        .skill_session_token(skill_key)
        .expect("retried skill token");
    assert!(!token_after_retry.is_empty());
    assert!(app.brain.failed_sessions().entries().is_empty());

    // Close the skill tab, fail again via worker prepare_launch (SkillFailed), then reopen
    // directly via run_skill_session to verify direct open also clears and allocates a new token.
    let tab_id = app.brain.skill_session_id(skill_key).unwrap();
    app.close_skill_session(tab_id);

    let missing = temporary.path().join("missing-skill-claude");
    app.context = app
        .context
        .replacing_agent_command_for_test(&missing.display().to_string());
    app.brain
        .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
    app.run_skill_session(skill_key);
    assert_eq!(app.brain.failed_sessions().entries().len(), 1);

    let fake_claude = compiled_fixture::fake_claude_bin();
    app.context = app
        .context
        .replacing_agent_command_for_test(&fake_claude.display().to_string());
    let direct_rec = TransportRecording::default();
    app.brain
        .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
    app.brain.replace_session_transport(direct_rec.transport());
    app.run_skill_session(skill_key);

    let token_direct = app
        .brain
        .skill_session_token(skill_key)
        .expect("direct reopen skill token");
    assert_ne!(token_direct, token_after_retry);
    assert!(app.brain.failed_sessions().entries().is_empty());

    // 3. WorkspaceSyncBusy defers into pending_skills without recording in FailedSessionRegistry.
    let triage = SkillSessionSpec::daily_triage();
    app.handle_failed_skill_launch(&triage, "busy-token", AgentError::WorkspaceSyncBusy);
    assert!(
        app.brain.failed_sessions().entries().is_empty(),
        "WorkspaceSyncBusy must not record a retryable failure"
    );
    assert!(app.brain.has_pending_skill_key(SkillSessionKey::DailyTriage));
    assert!(matches!(app.status.flash(), Some(FlashKind::Info(_))));
}

#[test]
fn fenced_generation_async_failure_does_not_record_in_failed_sessions() {
    let temporary = tempfile::tempdir().unwrap();
    let mut app = retry_app(&temporary, AgentKind::Claude);
    app.brain.use_real_async_workers_for_test();

    let gen1 = app
        .brain
        .schedule_pending_launch(PendingLaunchTarget::Main, |_| {
            Ok(PendingLaunchOutcome::Unit)
        })
        .expect("schedule gen1");

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut drained = Vec::new();
    while Instant::now() < deadline && drained.is_empty() {
        drained = app.brain.poll_pending_launches();
        if drained.is_empty() {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    assert_eq!(drained.len(), 1);
    assert_eq!(drained[0].generation, gen1);

    app.brain.cancel_pending_target(&PendingLaunchTarget::Main);
    let mut stale = drained.pop().unwrap();
    stale.outcome = Err(AgentError::Frontend(
        "stale fenced worker failure".to_owned(),
    ));
    app.dispatch_authorized_pending_launch(stale);

    assert!(
        app.brain.failed_sessions().entries().is_empty(),
        "canceled/fenced async failure must never record into FailedSessionRegistry"
    );
}

#[test]
fn main_async_failure_never_retains_or_replays_initial_prompt_on_retry() {
    let temporary = tempfile::tempdir().unwrap();
    let mut app = retry_app(&temporary, AgentKind::Claude);
    app.brain
        .replace_brain_transport(Box::new(FailingSpawnTransport));
    let secret_prompt = "secret-initial-prompt-must-not-replay";

    assert!(!app.open_or_focus_brain(Some(secret_prompt)));
    let entries = app.brain.failed_sessions().entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].target, FailedSessionTarget::Main);
    assert!(!entries[0].title.contains(secret_prompt));
    assert!(!entries[0].safe_cause.contains(secret_prompt));

    let repaired = TransportRecording::default();
    app.brain.replace_brain_transport(repaired.transport());
    app.retry_failed_session_command();

    assert!(app.brain.main_admitted());
    let specs = repaired.launch_specs();
    assert_eq!(specs.len(), 1);
    assert!(
        !specs[0].command.contains(secret_prompt),
        "retried Main launch must never replay prior initial_prompt: {}",
        specs[0].command
    );
    assert!(
        repaired.inputs().is_empty(),
        "retried Main launch must not send queued prior prompt input"
    );
    assert!(app.brain.failed_sessions().entries().is_empty());
}
