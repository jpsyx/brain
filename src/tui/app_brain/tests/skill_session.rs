use super::*;

use crate::skill_session::SkillSessionKey;

mod issued;

#[derive(Default)]
struct ExhaustedLaunchObservation {
    token: Option<String>,
    shutdowns: usize,
}

#[derive(Clone)]
struct CompletionSignalLaunchProbe {
    workspace: Arc<WorkspaceContext>,
    observation: Arc<Mutex<ExhaustedLaunchObservation>>,
}

impl CompletionSignalLaunchProbe {
    fn new(app: &App) -> Self {
        Self {
            workspace: Arc::clone(&app.context.command().workspace),
            observation: Arc::new(Mutex::new(ExhaustedLaunchObservation::default())),
        }
    }

    fn transport(&self) -> Box<dyn AgentTransport> {
        Box::new(self.clone())
    }

    fn token_opt(&self) -> Option<String> {
        self.observation
            .lock()
            .expect("exhausted launch observation")
            .token
            .clone()
    }

    fn shutdowns(&self) -> usize {
        self.observation
            .lock()
            .expect("exhausted launch observation")
            .shutdowns
    }
}

impl AgentTransport for CompletionSignalLaunchProbe {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        let token = spec
            .environment
            .iter()
            .find(|(name, _)| name == crate::skill_session::prompt::TOKEN_ENV)
            .map(|(_, value)| value.clone())
            .ok_or_else(|| AgentError::Transport("missing completion token".to_owned()))?;
        crate::skill_session::signal::record_done(&self.workspace, &token, &[])
            .map_err(|error| AgentError::Transport(error.to_string()))?;
        self.observation
            .lock()
            .expect("exhausted launch observation")
            .token = Some(token);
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
        self.observation
            .lock()
            .expect("exhausted launch observation")
            .shutdowns += 1;
        Ok(())
    }
}

#[test]
fn local_workspace_urls_use_the_ingress_accepted_at_registration() {
    let cli = Cli::parse_from(["tasks"]);
    let temporary = tempfile::tempdir().expect("temporary directory");
    let app = test_app(&temporary, &cli, AgentKind::Claude);

    assert_eq!(
        app.context.habits_url(4773),
        format!(
            "http://127.0.0.1:4773/local/{ACCEPTED_LOCAL_CAPABILITY}/w/{ACCEPTED_INGRESS}/habits"
        )
    );
    assert_eq!(
        app.context.session_done_url(4773),
        format!(
            "http://127.0.0.1:4773/local/{ACCEPTED_LOCAL_CAPABILITY}/w/{ACCEPTED_INGRESS}/session/done"
        )
    );
}

#[test]
fn open_triage_tab_launches_the_selected_ephemeral_untracked_controller() {
    let cli = Cli::parse_from(["tasks"]);

    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let mut app = test_app(&temporary, &cli, kind);
        let mut config = app.context.config().clone();
        config.access_mode = crate::access::AccessMode::WorkspaceOnly;
        app.context = app.context.replacing_config(config);
        let actor = app.brain.interactive_actor().clone();
        let recording = LaunchRecording::default();
        app.brain
            .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
        app.brain
            .replace_session_transport(Box::new(LaunchRecordingTransport {
                recording: recording.clone(),
                alive: false,
            }));

        app.open_triage_tab();

        let controller = app
            .active_brain_controller()
            .expect("skill session controller");
        assert_eq!(controller.kind(), kind);
        assert!(app.brain.has_skill_session(SkillSessionKey::DailyTriage));
        assert!(matches!(
            app.effective_brain_tab(),
            Some(BrainTab::Session(_))
        ));
        assert_eq!(app.shell.focus(), Panel::Brain);
        let spec = {
            let specs = recording.0.lock().expect("launch recording");
            assert_eq!(specs.len(), 1);
            specs[0].clone()
        };
        assert_workspace_only_launch_spec(
            &app,
            &spec,
            kind,
            &actor,
            &crate::skill_session::prompt::launch_prompt("/triage"),
        );
        assert_eq!(
            spec.environment
                .iter()
                .find(|(name, _)| name == "BRAIN_AGENT_KIND")
                .map(|(_, value)| value.as_str()),
            Some(kind.as_str())
        );
        assert!(
            spec.environment
                .iter()
                .any(|(name, _)| name == crate::skill_session::prompt::DONE_URL_ENV)
        );
        assert!(
            spec.environment
                .iter()
                .any(|(name, _)| name == crate::skill_session::prompt::TOKEN_ENV)
        );
        for forbidden in [
            "BRAIN_INSTANCE_ID",
            "BRAIN_STATE_DB",
            "BRAIN_RESPONSE_ID",
            "BRAIN_RECEIVER_JOB_TOKEN",
            "BRAIN_RECEIVER_OBSERVATION_PATH",
        ] {
            assert!(
                spec.environment.iter().all(|(name, _)| name != forbidden),
                "an ephemeral skill session must omit {forbidden}"
            );
        }
        let connection =
            rusqlite::Connection::open(app.context.state_db_path()).expect("state database");
        let registered: i64 = connection
            .query_row("SELECT COUNT(*) FROM brain_sessions", [], |row| row.get(0))
            .expect("session count");
        assert_eq!(registered, 0, "skill sessions remain untracked");
    }
}

#[test]
fn triage_completion_cleans_up_the_ephemeral_transport_and_signal_once() {
    let cli = Cli::parse_from(["tasks"]);
    let temporary = tempfile::tempdir().expect("temporary directory");
    let mut app = test_app(&temporary, &cli, AgentKind::Pi);
    let recording = TransportRecording::default();
    app.brain
        .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
    app.brain.replace_session_transport(recording.transport());

    app.open_triage_tab();
    let token = app
        .brain
        .skill_session_token(SkillSessionKey::DailyTriage)
        .expect("session token");
    crate::skill_session::signal::record_done(app.context.workspace(), &token, &[])
        .expect("completion signal");

    app.tick_skill_sessions();
    app.tick_skill_sessions();

    assert!(!app.brain.has_skill_session(SkillSessionKey::DailyTriage));
    assert_eq!(app.effective_brain_tab(), None);
    assert_eq!(app.shell.focus(), Panel::Tasks);
    assert!(!app.brain.any_panel_visible());
    assert_eq!(recording.shutdowns(), 1);
    assert!(crate::skill_session::signal::read_signal(app.context.workspace(), &token).is_none());
}

#[test]
fn failed_skill_completion_close_does_not_flash_success() {
    let cli = Cli::parse_from(["tasks"]);
    let temporary = tempfile::tempdir().expect("temporary directory");
    let mut app = test_app(&temporary, &cli, AgentKind::Pi);
    let recording = TransportRecording::default();
    recording.fail_next_shutdown("simulated stuck skill child");
    app.brain
        .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
    app.brain.replace_session_transport(recording.transport());

    app.open_triage_tab();
    let token = app
        .brain
        .skill_session_token(SkillSessionKey::DailyTriage)
        .expect("session token");
    crate::skill_session::signal::record_done(app.context.workspace(), &token, &[])
        .expect("completion signal");

    app.tick_skill_sessions();

    assert!(
        app.status
            .error()
            .is_some_and(|error| error.contains("session could not close")),
        "the failed close must still report its error, got {:?}",
        app.status.error()
    );
    let flash = match app.status.flash() {
        Some(crate::tui::modal_state::FlashKind::Info(text)) => text.clone(),
        _ => String::new(),
    };
    assert!(
        !flash.contains("complete"),
        "a failed completion must not flash success beside the error, got {flash:?}"
    );
}

#[test]
fn exhausted_skill_tab_ids_leave_the_current_tab_and_clean_up_the_rejected_launch() {
    let cli = Cli::parse_from(["tasks"]);
    let temporary = tempfile::tempdir().expect("temporary directory");
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let (watched_controller, _) = recording_controller(&app, true, "watched tab");
    let watched = app.insert_test_skill_session(
        SkillSessionKey::Custom(0),
        "Watched session",
        "watched-token",
        watched_controller,
    );
    let tabs_before = app.brain.skill_session_tab_ids();
    crate::tui::state::exhaust_skill_session_tab_ids(&mut app.brain);
    let launch = CompletionSignalLaunchProbe::new(&app);
    app.brain
        .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
    app.brain.replace_session_transport(launch.transport());

    app.open_triage_tab();

    assert_eq!(app.brain.skill_session_tab_ids(), tabs_before);
    assert!(!app.brain.has_skill_session(SkillSessionKey::DailyTriage));
    assert_eq!(app.effective_brain_tab(), Some(BrainTab::Session(watched)));
    assert_eq!(launch.shutdowns(), 0);
    assert!(
        launch.token_opt().is_none(),
        "exhausted admission must not spawn"
    );
    let Some(crate::tui::modal_state::FlashKind::Error(message)) = app.status.flash() else {
        panic!("tab allocation exhaustion must be reported as an error flash");
    };
    assert!(
        message.contains("Daily triage could not start") && message.contains("TabIdExhausted"),
        "unexpected error flash: {message}"
    );
}

#[test]
fn skip_button_marks_managed_daily_triage_done_without_launching_an_agent() {
    let cli = Cli::parse_from(["tasks"]);
    let temporary = tempfile::tempdir().expect("temporary directory");
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let mut config = app.context.config().clone();
    config.enable_triage_habits = true;
    app.context = app.context.replacing_config(config);

    let habits_path = app.context.workspace().root().join("tasks/habits.csv");
    std::fs::write(
        &habits_path,
        "task_uuid,task_id,task_name,status,due_date,recur_interval,recur_unit,created_date,completed_date,last_touched,assigned_to,system_key,priority,hard_deadline,see_also,notes,project,energy_level,context,estimated_duration,ideal_time\n\
         b3e6a475-9f8d-4cba-8e4d-e7eab4a30a6c,H35,Morning Triage,not_started,2026-08-04,1,days,2026-08-04,,,pablo,brain.triage.daily,p2,false,,,,,,,\n",
    )
    .expect("write managed daily triage habit");
    app.reload_tasks()
        .expect("reload after seeding the managed habit");

    // Press Skip on the daily-triage nudge.
    app.overlay = Some(crate::tui::overlay::Overlay::TaskConfirmation(
        crate::tui::modal_state::ConfirmState::run_triage(
            "H35".to_owned(),
            "Morning Triage".to_owned(),
        ),
    ));
    crate::tui::handlers::run_confirm_skip(&mut app);

    // The modal is dismissed and no agent panel was launched — Skip is a pure
    // in-process CSV mutation.
    assert!(app.overlay.is_none(), "modal should be dismissed");
    assert!(
        app.brain.main_controller().is_none(),
        "Skip must not launch the main brain panel"
    );
    assert!(
        !app.brain.has_skill_session(SkillSessionKey::DailyTriage),
        "Skip must not open a triage tab"
    );

    // Today's occurrence is completed and tomorrow's is spawned.
    let csv = std::fs::read_to_string(&habits_path).expect("read habits");
    assert!(
        csv.contains("H35,Morning Triage,done,2026-08-04"),
        "today's occurrence not marked done; got:\n{csv}"
    );
    assert!(
        csv.contains("Morning Triage,not_started,2026-08-05,1,days"),
        "next occurrence not spawned; got:\n{csv}"
    );
}

#[test]
fn unrestricted_triage_launch_does_not_parse_malformed_machine_capabilities() {
    use std::collections::{BTreeMap, BTreeSet};

    let cli = Cli::parse_from(["tasks"]);
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let mut app = test_app(&temporary, &cli, kind);
        let mut config = app.context.config().clone();
        config.access_mode = crate::access::AccessMode::Unrestricted;
        app.context = app.context.replacing_config(config);
        let name = app.context.workspace().name().clone();
        let mut environment =
            crate::workspace::RegistryStore::load_from(app.context.command().registry_store.path())
                .expect("current registry")
                .workspaces[&name]
                .env
                .clone();
        environment.insert(
            "agent_capabilities".to_owned(),
            serde_json::json!({"mcps": "malformed"}),
        );
        app.context
            .command()
            .registry_store
            .replace(&crate::workspace::MachineRegistry {
                schema_version: crate::workspace::REGISTRY_SCHEMA_VERSION,
                default_workspace: name.clone(),
                workspaces: BTreeMap::from([(
                    name,
                    crate::workspace::WorkspaceRecord {
                        workspace_id: app.context.workspace().id(),
                        root: app.context.workspace().root().to_path_buf(),
                        aliases: BTreeSet::new(),
                        local_user_id: "pablo".to_owned(),
                        receiver_enabled: false,
                        env: environment,
                    },
                )]),
                env: serde_json::Map::new(),
            })
            .expect("malformed unused machine capabilities");
        let recording = LaunchRecording::default();
        app.brain
            .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
        app.brain
            .replace_session_transport(Box::new(LaunchRecordingTransport {
                recording: recording.clone(),
                alive: false,
            }));

        app.open_triage_tab();

        assert!(app.brain.has_skill_session(SkillSessionKey::DailyTriage));
        let specs = recording.0.lock().expect("launch recording");
        assert_eq!(specs.len(), 1);
        assert!(!specs[0].command.contains("--mcp-config"));
        assert_shared_launch_instructions(&specs[0], kind, "interactive");
        assert!(!specs[0].command.contains("Do not read, inspect, modify"));
        drop(specs);
    }
}

mod configured;
mod quiet;

mod ownership;
