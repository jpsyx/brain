//! Ordered startup acquisition and application assembly for [`TuiRuntime`].

use anyhow::{Context, Result};

use crate::config::Config;
use crate::server::control::HeartbeatWorker;
use crate::state::Db;
use crate::sync::periodic::PeriodicPullHandle;
use crate::sync::watch::WatcherHandle;
use crate::tui::app_state::AppInit;
use crate::tui::search_view::build_search;
use crate::tui::shell::ZshFunctionRunner;
use crate::tui::singleton::Guard;
use crate::tui::{App, TuiLaunch};

use super::TuiRuntime;
use super::shutdown::{AcquisitionStage, RuntimeLifecycle, StartupResources};
use super::terminal::TerminalSession;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) struct StartupSyncPlan {
    pub(in crate::tui) launch_sync: bool,
    pub(in crate::tui) arm_refresh: bool,
    pub(in crate::tui) check_now: bool,
}

pub(in crate::tui) const fn startup_sync_plan(
    sync_configured: bool,
    suppress_alert: bool,
) -> StartupSyncPlan {
    StartupSyncPlan {
        launch_sync: sync_configured,
        arm_refresh: sync_configured,
        check_now: !suppress_alert,
    }
}

/// True when the shell hands sync to the v2 runner rather than the legacy
/// services: a switched-off protocol 2 block gets neither.
pub(in crate::tui) fn binds_sync_engine(config: &crate::sync::config::SyncConfig) -> bool {
    crate::sync::v2::engine_active(config)
}

pub(in crate::tui) const fn periodic_pull_enabled(sync_configured: bool) -> bool {
    sync_configured
}

pub(in crate::tui) fn acquire_singleton_then_refresh(
    workspace: &crate::workspace::WorkspaceContext,
    refresh: impl FnOnce(&std::path::Path) -> Result<()>,
) -> Result<Guard> {
    let guard = Guard::acquire(workspace)?;
    refresh(workspace.root())?;
    Ok(guard)
}

pub(in crate::tui) fn load_startup_config(
    workspace: &crate::workspace::WorkspaceContext,
) -> Result<Config> {
    Config::try_load_for_startup(workspace)
}

fn register_server_lease(
    command_context: &crate::workspace::CommandContext,
) -> Result<HeartbeatWorker> {
    let client = crate::server::control::ServerClient::default();
    let manifest = crate::workspace::WorkspaceManifest::load(
        command_context.workspace.root(),
        env!("CARGO_PKG_VERSION"),
    )?;
    let mut registration = crate::server::control::LeaseRegistration {
        generation: crate::server::lifecycle::ServerGeneration::new(),
        lease_id: crate::server::lifecycle::LeaseId::new(),
        workspace_id: command_context.workspace.id(),
        canonical_name: command_context.workspace.name().to_string(),
        ingress_id: manifest.receiver_ingress_id().into(),
        tui_pid: std::process::id(),
        resolved_root: command_context.workspace.root().to_path_buf(),
    };
    client.connect_and_register(&mut registration)?;
    Ok(HeartbeatWorker::start(client, registration))
}

pub(super) struct RuntimeBuilder {
    launch: Option<TuiLaunch>,
    lifecycle: RuntimeLifecycle,
}

struct PreparedRuntime {
    terminal: TerminalSession,
    app: App,
    watcher: Option<WatcherHandle>,
    periodic_puller: Option<PeriodicPullHandle>,
}

impl RuntimeBuilder {
    pub(super) const fn new(launch: TuiLaunch) -> Self {
        Self {
            launch: Some(launch),
            lifecycle: RuntimeLifecycle::new(),
        }
    }

    pub(super) fn start(mut self) -> Result<TuiRuntime> {
        let singleton = self.acquire_workspace_boundary()?;
        let server_lease = self.start_server_lease()?;
        let startup_resources = StartupResources::new(server_lease);
        let prepared =
            startup_resources.prepare(|server_lease| self.prepare_runtime(server_lease))?;
        let lifecycle = self.lifecycle;
        Ok(prepared.finish(|prepared, server_lease| {
            let PreparedRuntime {
                terminal,
                app,
                watcher,
                periodic_puller,
            } = prepared;
            TuiRuntime {
                terminal,
                app,
                server_lease: Some(server_lease),
                watcher,
                periodic_puller,
                lifecycle,
                singleton,
            }
        }))
    }

    fn prepare_runtime(&mut self, server_lease: &HeartbeatWorker) -> Result<PreparedRuntime> {
        let assignment = self.prepare_assignment()?;
        let terminal = self.acquire_terminal()?;
        let (mut app, startup_destination) = self.build_application(server_lease, assignment)?;
        Self::launch_initial_agent_sessions(&mut app, startup_destination);
        let (watcher, periodic_puller) = self.start_sync_services(&mut app)?;
        anyhow::ensure!(
            self.lifecycle.is_running(),
            "TUI runtime startup is incomplete"
        );
        Ok(PreparedRuntime {
            terminal,
            app,
            watcher,
            periodic_puller,
        })
    }

    fn launch(&self) -> Result<&TuiLaunch> {
        self.launch
            .as_ref()
            .context("TUI launch request was already consumed")
    }

    fn acquire_workspace_boundary(&mut self) -> Result<Guard> {
        let workspace = &self.launch()?.command_context.workspace;
        let singleton = acquire_singleton_then_refresh(workspace, |root| {
            if crate::sync::v2::contact::awaiting(workspace) {
                Ok(())
            } else {
                crate::command::server::refresh_agent_hooks(root)
            }
        })?;
        self.lifecycle
            .record_acquired(AcquisitionStage::WorkspaceSingleton)?;
        Ok(singleton)
    }

    fn start_server_lease(&mut self) -> Result<HeartbeatWorker> {
        let lease = register_server_lease(&self.launch()?.command_context)?;
        self.lifecycle
            .record_acquired(AcquisitionStage::ServerLease)?;
        Ok(lease)
    }

    fn prepare_assignment(
        &self,
    ) -> Result<(
        crate::tasks::task::AssignmentContext,
        Option<crate::users::UserId>,
    )> {
        let launch = self.launch()?;
        let assignment = crate::tasks::task::assignment_context_for_workspace(
            &launch.command_context.workspace,
            &launch.command_context.actor,
        )?;
        let filter = crate::tasks::task::assignment_filter_for_startup(
            &assignment,
            launch.task_options.assigned_to.as_deref(),
        )?;
        Ok((assignment, filter))
    }

    fn acquire_terminal(&mut self) -> Result<TerminalSession> {
        let terminal = TerminalSession::acquire()?;
        self.lifecycle.record_acquired(AcquisitionStage::Terminal)?;
        Ok(terminal)
    }

    fn build_application(
        &mut self,
        server_lease: &HeartbeatWorker,
        assignment: (
            crate::tasks::task::AssignmentContext,
            Option<crate::users::UserId>,
        ),
    ) -> Result<(App, crate::main_view::StartupDestination)> {
        let launch = self
            .launch
            .take()
            .context("TUI launch request was already consumed")?;
        let TuiLaunch {
            command_context,
            view,
            task_options,
            agent_kind,
            today,
            csv_path,
            all_tasks,
            all_habits,
            active_view,
            initial_search,
            skip_daily_triage_check,
        } = launch;
        let configured =
            crate::env::resolve_one(&command_context, crate::main_view::STARTUP_VIEW_ENV_VAR);
        let startup_destination =
            crate::main_view::startup_destination(configured.as_deref(), !all_tasks.is_empty());
        let db = Db::open(&command_context.workspace)?;
        let config = load_startup_config(&command_context.workspace)?;
        let _ = crate::agent::SessionStore::reap_dead_locks(&db);
        let scope = crate::agent::SessionScope::new(
            agent_kind,
            command_context.workspace.id(),
            command_context.actor.clone(),
        );
        let manual_sessions = db.manual_sessions(&scope)?;
        let instance = manual_sessions
            .iter()
            .find(|record| record.role == crate::manual_session::ManualSessionRole::Main)
            .map_or_else(
                || {
                    crate::manual_session::ManualSessionId::new()
                        .as_str()
                        .to_owned()
                },
                |record| record.id.as_str().to_owned(),
            );
        let brain_root = command_context.workspace.root().to_path_buf();
        let panel_side = db.get_panel_side();
        let search = build_search(&brain_root);
        let receiver_enabled = crate::command::server::receiver_enabled(&command_context)
            .unwrap_or_else(|error| {
                crate::logging::log(format!("receiver intent load failed: {error:#}"));
                false
            });
        let receiver = crate::tui::receiver::ReceiverRuntime::new(receiver_enabled);
        let app = App::new(AppInit {
            command_context,
            view,
            task_options,
            today,
            csv_path,
            all_tasks,
            all_habits,
            assignment: assignment.0,
            assignment_filter: assignment.1,
            active_view,
            initial_search,
            agenda_runner: Box::new(ZshFunctionRunner::new("agenda")),
            open_runner: Box::new(ZshFunctionRunner::new("")),
            config,
            agent_kind,
            instance,
            manual_sessions,
            db,
            search,
            panel_side,
            skip_daily_triage_check,
            server_ingress: server_lease.ingress_id(),
            server_local_capability: server_lease.lease_id(),
            receiver,
        });
        self.lifecycle
            .record_acquired(AcquisitionStage::Application)?;
        Ok((app, startup_destination))
    }

    fn launch_initial_agent_sessions(
        app: &mut App,
        startup_destination: crate::main_view::StartupDestination,
    ) {
        crate::logging::log("workspace shared-server lease ready");
        app.restore_manual_sessions();
        app.shell.apply_startup_destination(startup_destination);
    }

    fn start_sync_services(
        &mut self,
        app: &mut App,
    ) -> Result<(Option<WatcherHandle>, Option<PeriodicPullHandle>)> {
        let workspace = app.context.command().workspace.clone();
        let sync_config = crate::sync::config::SyncConfig::load(app.context.command());
        if binds_sync_engine(&sync_config) {
            // The runner owns the watcher, the polling and the startup check.
            app.start_sync_engine();
            app.seed_triage_day(chrono::Local::now().naive_local());
            self.lifecycle
                .record_acquired(AcquisitionStage::BackgroundServices)?;
            return Ok((None, None));
        }
        let sync_configured = sync_config.is_configured();
        let plan = startup_sync_plan(sync_configured, app.status.daily_triage_check_disabled());
        let seen = plan.arm_refresh.then(|| {
            crate::sync::journal::Journal::open(&workspace.paths().sync_journal())
                .ok()
                .and_then(|journal| journal.latest_successful_downstream_id().ok())
                .flatten()
        });
        if plan.launch_sync {
            let _ = crate::sync::trigger::spawn_detached_sync(
                &workspace,
                crate::sync::args::Direction::Pull,
            );
        }
        if let Some(seen) = seen {
            app.arm_triage_gate(seen, std::time::Instant::now());
        } else if plan.check_now {
            app.check_daily_triage();
        }
        app.seed_triage_day(chrono::Local::now().naive_local());

        let watcher = if sync_config.watch_effective() {
            crate::sync::watch::spawn_watcher(workspace.clone(), &sync_config).ok()
        } else {
            None
        };
        let periodic_puller = periodic_pull_enabled(sync_configured)
            .then(|| crate::sync::periodic::spawn_periodic_puller(workspace));
        self.lifecycle
            .record_acquired(AcquisitionStage::BackgroundServices)?;
        Ok((watcher, periodic_puller))
    }
}
