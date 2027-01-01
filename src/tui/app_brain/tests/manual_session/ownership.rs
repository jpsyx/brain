use super::*;
use crate::ownership::model::{LaunchState, SessionRole};

mod claim_storage;
mod close_responsiveness;
mod hook_between_tries;
mod pending_rename;
mod post_startup_locks;
mod reopen_pending;
mod reservation_responsiveness;
mod startup_exit;
mod tab_exhaustion;
mod title_responsiveness;
mod waiting_hooks;

#[test]
fn a_live_owner_prevents_fresh_replacement_when_the_frontend_declines_resume() {
    use super::restoration::{persist, saved_record};
    use crate::ownership::test_support::{identity, ownership};

    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir_in("/tmp").unwrap();
        let saved = saved_record("saved-main", "missing-history", "Brain", 0);
        let cli = Cli::parse_from(["tasks"]);
        let prior = test_app(&temporary, &cli, kind);
        persist(&prior, &saved);
        drop(prior);
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let elsewhere = ownership(&mine.home().path, "brain", true, std::process::id());
        let mut launch = identity("accounts", "missing-history", SessionRole::Additional);
        launch.frontend = kind;
        let _lease = elsewhere.claim(launch).unwrap();
        let recording = TransportRecording::default();
        app.brain.replace_brain_transport(recording.transport());

        app.restore_manual_sessions();

        assert_eq!(
            app.services
                .manual_sessions(&interactive_scope(&app))
                .unwrap(),
            [saved],
            "{kind:?}"
        );
        assert!(recording.launch_specs().is_empty());
        let error = app.status.error().unwrap_or_default();
        assert!(
            error.contains("already open in brain, tab accounts tab"),
            "{error}"
        );
    }
}

#[test]
fn main_records_every_frontend_and_reserves_until_runtime_shutdown() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir_in("/tmp").unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        app.brain
            .replace_brain_transport(TransportRecording::default().transport());
        assert!(app.open_or_focus_brain(None));
        let rows = owned_launches(&temporary);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (
                rows[0].role,
                rows[0].tab_title.as_str(),
                rows[0].frontend,
                rows[0].state
            ),
            (SessionRole::Main, "Brain", kind, LaunchState::Spawning)
        );
        assert_eq!(rows[0].native_id.is_some(), kind != AgentKind::Codex);
        app.close_main_session();
        assert_eq!(owned_launches(&temporary)[0].state, LaunchState::Reserved);
        let mut runtime = crate::tui::runtime::TuiRuntime::for_test(app, temporary.path()).unwrap();
        runtime.shutdown().unwrap();
        assert!(owned_launches(&temporary).is_empty());
        assert!(
            crate::ownership::schema::Record::open(
                &mine.home().path,
                crate::ownership::test_support::BOOT
            )
            .unwrap()
            .contents()
            .unwrap()
            .tuis
            .is_empty()
        );
    }
}

#[test]
fn fresh_main_releases_the_closed_conversation() {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let first = owned_launches(&temporary)[0].native_id.clone();
    app.close_main_session();
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    assert!(
        owned_launches(&temporary)
            .iter()
            .any(|row| { row.native_id == first && row.state == LaunchState::Reserved })
    );
    mine.maintain(|_| None).unwrap();
    let rows = owned_launches(&temporary);
    assert_eq!(rows.len(), 1);
    assert_ne!(rows[0].native_id, first);
}

#[test]
fn additional_rename_and_close_update_the_machine_record_for_every_frontend() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir_in("/tmp").unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        // Config refresh must preserve the ownership context.
        app.context = app.context.replacing_config(app.context.config().clone());
        app.brain
            .replace_manual_transport(TransportRecording::default().transport());
        app.start_manual_session(name("Taxes"));
        let tab = active_additional(&app);
        let rows = owned_launches(&temporary);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].role, rows[0].tab_title.as_str(), rows[0].frontend),
            (SessionRole::Additional, "Taxes", kind)
        );
        assert_eq!(rows[0].native_id.is_some(), kind != AgentKind::Codex);
        app.rename_manual_session(tab, &name("Accounts")).unwrap();
        assert_eq!(app.active_brain_tab_title(), Some("Accounts"));
        mine.maintain(|_| None).unwrap();
        assert_eq!(owned_launches(&temporary)[0].tab_title, "Accounts");
        app.close_manual_session(tab);
        assert!(owned_launches(&temporary).is_empty());
    }
}

#[test]
fn reserved_main_reopen_failure_releases_machine_claim_but_keeps_exact_db_reservation() {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (mut app, _mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let bound = owned_launches(&temporary)[0].native_id.clone().unwrap();
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &bound);
    app.close_main_session();
    let failing = TransportRecording::default();
    failing.fail_next_spawn("simulated spawn error");
    app.brain.replace_brain_transport(failing.transport());
    app.open_or_focus_brain(None);
    assert!(owned_launches(&temporary).is_empty());
    assert!(matches!(
        app.brain.main_history(),
        crate::tui::app_manual_session::MainHistoryState::Reserved(_)
    ));
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &interactive_scope(&app)),
        Some(bound.clone())
    );
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let rows = owned_launches(&temporary);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].native_id.as_deref(), Some(bound.as_str()));
}

#[test]
fn unavailable_record_prevents_actual_manual_spawn() {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
    std::fs::remove_dir_all(crate::ownership::schema::ownership_dir(&mine.home().path)).unwrap();
    let recording = TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());
    app.open_or_focus_brain(None);
    assert!(recording.launch_specs().is_empty());
    assert!(
        app.status
            .error()
            .unwrap_or_default()
            .contains("restart this computer")
    );
}

#[test]
fn actual_reserved_main_collision_names_the_owner_without_leaking_into_logs() {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let bound = owned_launches(&temporary)[0].native_id.clone().unwrap();
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &bound);
    app.close_main_session();
    mine.release_reserved_main().unwrap();
    let elsewhere = crate::ownership::test_support::ownership(
        &mine.home().path,
        "brain",
        true,
        std::process::id(),
    );
    let _lease = elsewhere
        .claim(crate::ownership::handle::LaunchIdentity {
            nonce: uuid::Uuid::new_v4().to_string(),
            instance_id: None,
            tab_title: "PRIVATE-ACCOUNTS".to_owned(),
            role: SessionRole::Additional,
            frontend: AgentKind::Claude,
            native_id: Some(bound),
        })
        .unwrap();
    let recording = TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());
    let logs = crate::logging::capture_logs(|| {
        app.open_or_focus_brain(None);
    });
    assert!(recording.launch_specs().is_empty());
    assert!(
        app.status
            .error()
            .unwrap()
            .contains("already open in brain, tab PRIVATE-ACCOUNTS")
    );
    assert!(
        !logs.iter().any(|line| line.contains("PRIVATE-ACCOUNTS")),
        "{logs:?}"
    );
    assert_eq!(owned_launches(&temporary).len(), 1);
}

#[test]
fn a_waiting_message_is_not_started_while_the_server_does_not_have_this_tui() {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (mut app, _ownership) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.receiver.record_intent(true);
    let db = Db::open(app.context.workspace()).unwrap();
    super::super::receiver_durable_support::accept_email_job(&app, &db, "hello", 100);
    let recording = TransportRecording::default();
    app.brain.replace_receiver_transport(recording.transport());

    app.receiver.set_server_registered(false);
    app.tick_receiver();
    assert!(recording.launch_specs().is_empty());
    app.receiver.set_server_registered(true);
    app.tick_receiver();
    assert_eq!(recording.launch_specs().len(), 1);
    // A running answer is not interrupted by a lost server.
    app.receiver.set_server_registered(false);
    app.tick_receiver();
    assert_eq!(recording.shutdowns(), 0);
}

/// A TUI whose server is gone. Its heartbeats follow `clock`.
fn worker_without_a_server(
    app: &App,
    home: &Path,
    clock: impl crate::server::control::HeartbeatClock,
) -> crate::server::control::HeartbeatWorker {
    use crate::server::lifecycle::{IngressId, LeaseId, ServerGeneration, ServerPaths};

    let workspace = app.context.workspace();
    crate::server::control::HeartbeatWorker::start_with_clock(
        crate::server::control::ServerClient::with_launch_context(
            ServerPaths::from_home(&home.join("no-server")),
            "/usr/bin/false".into(),
            home.to_path_buf(),
        ),
        crate::server::control::LeaseRegistration {
            tui_id: app.context.ownership().map(|ownership| ownership.tui_id()),
            generation: ServerGeneration::new(),
            lease_id: LeaseId::new(),
            workspace_id: workspace.id(),
            canonical_name: workspace.name().to_string(),
            ingress_id: IngressId::from(workspace.id()),
            tui_pid: std::process::id(),
            resolved_root: workspace.root().to_path_buf(),
        },
        clock,
    )
}

/// One heartbeat per message, for a TUI that looks for no other server.
struct ToldClock {
    tick: std::sync::mpsc::Receiver<()>,
    waiting: std::sync::mpsc::Sender<()>,
}

impl crate::server::control::HeartbeatClock for ToldClock {
    fn wait_for_tick(&mut self, _stop: &std::sync::mpsc::Receiver<()>) -> bool {
        let _ = self.waiting.send(());
        self.tick.recv().is_ok()
    }

    fn may_register(&self) -> bool {
        false
    }
}

#[test]
fn the_receiver_learns_from_the_heartbeat_that_the_server_is_gone() {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (mut app, _ownership) = test_app_with_ownership(&temporary, AgentKind::Claude);
    let (tick, tick_rx) = std::sync::mpsc::channel();
    let (waiting_tx, waiting) = std::sync::mpsc::channel();
    let worker = worker_without_a_server(
        &app,
        temporary.path(),
        ToldClock {
            tick: tick_rx,
            waiting: waiting_tx,
        },
    );
    // Dropped before the worker, so a failed assertion does not wait for it.
    let tick = tick;
    let deadline = std::time::Duration::from_secs(10);
    waiting.recv_timeout(deadline).unwrap();
    crate::tui::runtime::tick::drain_server_health(&mut app, &worker);
    assert!(app.receiver_may_start());

    tick.send(()).unwrap();
    waiting.recv_timeout(deadline).unwrap();
    crate::tui::runtime::tick::drain_server_health(&mut app, &worker);
    assert!(!app.receiver_may_start());
}

#[test]
fn a_quit_stops_its_agents_before_it_gives_up_the_lease_and_needs_no_server() {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (mut app, _ownership) = test_app_with_ownership(&temporary, AgentKind::Claude);
    let recording = TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());
    assert!(app.open_or_focus_brain(None));
    let (tick, tick_rx) = std::sync::mpsc::channel();
    let worker = worker_without_a_server(
        &app,
        temporary.path(),
        ToldClock {
            tick: tick_rx,
            waiting: std::sync::mpsc::channel().0,
        },
    );
    drop(tick);
    let mut runtime = crate::tui::runtime::TuiRuntime::for_test(app, temporary.path()).unwrap();
    runtime.set_server_lease_for_test(worker);

    let logs = crate::logging::capture_logs(|| runtime.shutdown().unwrap());

    let at = |text: &str| logs.iter().position(|line| line.contains(text)).unwrap();
    assert!(at("ingress was not stopped") < at("stage=ShutdownAgentControllers"));
    assert!(at("stage=LeaveOwnership") < at("shared-server lease unregister failed"));
    assert_eq!(recording.shutdowns(), 1);
}

pub(super) mod recovery;
