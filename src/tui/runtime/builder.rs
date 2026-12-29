//! Ordered startup acquisition and application assembly for [`TuiRuntime`].

use std::time::Instant;

use anyhow::{Context, Result};

use crate::config::Config;
use crate::server::control::HeartbeatWorker;
use crate::state::Db;
use crate::tui::app_state::AppInit;
use crate::tui::search_view::build_search;
use crate::tui::shell::ZshFunctionRunner;
use crate::tui::singleton::Guard;
use crate::tui::{App, TuiLaunch};

use super::TuiRuntime;
use super::active_logs::publish_active_logs_sidecar;
use super::legacy::LegacyServices;
use super::shutdown::{AcquisitionStage, RuntimeLifecycle, StartupResources};
use super::terminal::TerminalSession;

/// Run one startup stage, logging its duration and, on failure, its full
/// error chain before the error propagates.
fn timed_stage<T>(stage: &str, run: impl FnOnce() -> Result<T>) -> Result<T> {
    let started = Instant::now();
    match run() {
        Ok(value) => {
            crate::logging::log(format!(
                "tui startup stage={stage} elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            Ok(value)
        }
        Err(error) => {
            crate::logging::log(format!(
                "tui startup stage={stage} failed elapsed_ms={} error={}",
                started.elapsed().as_millis(),
                crate::logging::format_error_chain(error.as_ref())
            ));
            Err(error)
        }
    }
}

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
    ownership: &crate::ownership::handle::Ownership,
) -> Result<HeartbeatWorker> {
    let client = crate::server::control::ServerClient::default();
    let manifest = crate::workspace::WorkspaceManifest::load(
        command_context.workspace.root(),
        env!("CARGO_PKG_VERSION"),
    )?;
    let mut registration = crate::server::control::LeaseRegistration {
        tui_id: Some(ownership.tui_id()),
        generation: crate::server::lifecycle::ServerGeneration::new(),
        lease_id: crate::server::lifecycle::LeaseId::new(),
        workspace_id: command_context.workspace.id(),
        canonical_name: command_context.workspace.name().to_string(),
        ingress_id: manifest.receiver_ingress_id().into(),
        tui_pid: std::process::id(),
        resolved_root: command_context.workspace.root().to_path_buf(),
    };
    client.connect_and_register(&mut registration)?;
    Ok(HeartbeatWorker::start_owned(
        client,
        registration,
        ownership.clone(),
    ))
}

pub(super) struct RuntimeBuilder {
    launch: Option<TuiLaunch>,
    lifecycle: RuntimeLifecycle,
}

struct PreparedRuntime {
    terminal: TerminalSession,
    app: App,
    legacy: LegacyServices,
}

impl RuntimeBuilder {
    pub(super) const fn new(launch: TuiLaunch) -> Self {
        Self {
            launch: Some(launch),
            lifecycle: RuntimeLifecycle::new(),
        }
    }

    pub(super) fn start(mut self) -> Result<TuiRuntime> {
        let startup_started = Instant::now();
        crate::logging::log("tui startup begin");
        let singleton = timed_stage("acquire_workspace_boundary", || {
            self.acquire_workspace_boundary()
        })?;
        let live = self.register_live_tui_and_handoff_guard()?;
        let ownership = timed_stage("register_ownership", || {
            let ownership =
                super::ownership::register(&self.launch()?.command_context.workspace, &live)?;
            self.lifecycle
                .record_acquired(AcquisitionStage::Ownership)?;
            Ok(ownership)
        })?;
        let runtime = super::ownership::complete_startup(&ownership, |ownership| {
            let server_lease =
                timed_stage("start_server_lease", || self.start_server_lease(&ownership))?;
            let startup_resources = StartupResources::new(server_lease);
            let prepared = startup_resources
                .prepare(|server_lease| self.prepare_runtime(server_lease, &ownership))?;
            let lifecycle = self.lifecycle;
            let runtime = prepared.finish(|prepared, server_lease| {
                let PreparedRuntime {
                    terminal,
                    app,
                    legacy,
                } = prepared;
                TuiRuntime {
                    terminal,
                    app,
                    server_lease: Some(server_lease),
                    ownership: Some(ownership),
                    legacy,
                    lifecycle,
                    _live: live,
                    singleton,
                }
            });
            Ok(runtime)
        })?;
        publish_active_logs_sidecar(runtime.app.context.workspace().paths());
        crate::logging::log(format!(
            "tui startup complete elapsed_ms={}",
            startup_started.elapsed().as_millis()
        ));
        Ok(runtime)
    }

    fn register_live_tui_and_handoff_guard(
        &mut self,
    ) -> Result<crate::startup_migration::live::LiveGuard> {
        let live = timed_stage("register_live_tui", || {
            let workspace = &self.launch()?.command_context.workspace;
            crate::startup_migration::live::LiveGuard::register_tui(
                &crate::startup_migration::home_dir()?,
                workspace.id(),
                workspace.name().as_str(),
            )
        })?;
        // Hand off startup.lock only after the kernel-flocked live record is
        // durably published on disk so there is never an invisible window.
        let startup_guard = self
            .launch
            .as_mut()
            .and_then(|launch| launch.startup_guard.take());
        drop(startup_guard);
        Ok(live)
    }

    fn prepare_runtime(
        &mut self,
        server_lease: &HeartbeatWorker,
        ownership: &crate::ownership::handle::Ownership,
    ) -> Result<PreparedRuntime> {
        let assignment = timed_stage("prepare_assignment", || self.prepare_assignment())?;
        let terminal = timed_stage("acquire_terminal", || self.acquire_terminal())?;
        let (mut app, startup_destination) = timed_stage("build_application", || {
            self.build_application(server_lease, ownership, assignment)
        })?;
        let restore_started = Instant::now();
        Self::launch_initial_agent_sessions(&mut app, startup_destination);
        crate::logging::log(format!(
            "tui startup stage=restore_manual_sessions elapsed_ms={}",
            restore_started.elapsed().as_millis()
        ));
        let legacy = timed_stage("start_sync_services", || self.start_sync_services(&mut app))?;
        anyhow::ensure!(
            self.lifecycle.is_running(),
            "TUI runtime startup is incomplete"
        );
        Ok(PreparedRuntime {
            terminal,
            app,
            legacy,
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

    fn start_server_lease(
        &mut self,
        ownership: &crate::ownership::handle::Ownership,
    ) -> Result<HeartbeatWorker> {
        let lease = register_server_lease(&self.launch()?.command_context, ownership)?;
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
        ownership: &crate::ownership::handle::Ownership,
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
            no_manual_sessions,
            startup_guard: _,
        } = launch;
        let configured =
            crate::env::resolve_one(&command_context, crate::main_view::STARTUP_VIEW_ENV_VAR);
        let startup_destination =
            crate::main_view::startup_destination(configured.as_deref(), !all_tasks.is_empty());
        let db = Db::open(&command_context.workspace)?.with_ownership(Some(ownership.clone()));
        let config = load_startup_config(&command_context.workspace)?;
        match crate::agent::SessionStore::reap_dead_locks(&db) {
            Ok(()) => crate::logging::log("session dead locks reaped"),
            Err(error) => crate::logging::log(format!(
                "session dead lock reap failed error={}",
                crate::logging::format_error_chain(error.as_ref())
            )),
        }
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
            ownership: Some(ownership.clone()),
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
            no_manual_sessions,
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
        if !app.brain.main_admitted() {
            app.shell.focus_tasks();
        }
    }

    fn start_sync_services(&mut self, app: &mut App) -> Result<LegacyServices> {
        app.start_sync_routing();
        let mut legacy = LegacyServices::default();
        if let Some(request) = app.take_legacy_request() {
            legacy.apply(request, app.context.command());
        }
        app.seed_triage_day(chrono::Local::now().naive_local());
        self.lifecycle
            .record_acquired(AcquisitionStage::BackgroundServices)?;
        Ok(legacy)
    }
}
