//! Ordered startup acquisition and application assembly for [`TuiRuntime`].

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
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

/// Publish this session's `active-logs.json` sidecar, adopt any live shared
/// server / sync-runner companion logs, keep the sidecar fresh on every
/// rotation or companion change, and kick off non-blocking retention.
fn publish_active_logs_sidecar(workspace_paths: &crate::workspace::WorkspacePaths) {
    let server_paths = crate::server::lifecycle::ServerPaths::default();
    for pointer_path in [
        crate::logging::index::server_active_log_path(&server_paths),
        crate::logging::index::runner_active_log_path(workspace_paths),
    ] {
        if let Some(pointer) = crate::logging::index::read_live_active_pointer(&pointer_path) {
            crate::logging::log(format!(
                "tui logs companion adopted role_files={} pid={}",
                pointer.files.len(),
                pointer.pid
            ));
            for file in pointer.files {
                crate::logging::register_related_file(file);
            }
        }
    }
    let active_logs_path = crate::logging::index::workspace_active_logs_path(workspace_paths);
    let session_started = crate::logging::session_files()
        .iter()
        .map(|file| file.started_at)
        .min()
        .unwrap_or_else(chrono::Local::now);
    let pid = std::process::id();
    let write_sidecar = {
        let active_logs_path = active_logs_path.clone();
        move |files: &[crate::logging::SessionLogFile]| {
            let Some(current) = files.iter().find(|file| file.is_current) else {
                return;
            };
            let pointer = crate::logging::index::ActiveSessionPointer {
                pid,
                generation: None,
                started_at: session_started,
                current_path: current.path.clone(),
                files: files.to_vec(),
            };
            if let Err(error) =
                crate::logging::index::write_active_pointer(&active_logs_path, &pointer)
            {
                crate::logging::log(format!(
                    "tui active-logs sidecar write failed error={error}"
                ));
            }
        }
    };
    crate::logging::set_on_session_change(Some(Arc::new(write_sidecar)));
    write_active_logs_sidecar_now(&active_logs_path, pid, session_started);
    let protected: HashSet<PathBuf> = crate::logging::session_files()
        .into_iter()
        .map(|file| file.path)
        .collect();
    let logs_dir = crate::logging::path()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(crate::logging::default_logs_dir);
    crate::logging::retention::spawn_background_cleanup_if_due(
        logs_dir,
        Some(server_paths.log()),
        protected,
    );
    crate::logging::log("tui active-logs sidecar published; retention cleanup scheduled");
}

fn write_active_logs_sidecar_now(
    active_logs_path: &std::path::Path,
    pid: u32,
    session_started: chrono::DateTime<chrono::Local>,
) {
    let files = crate::logging::session_files();
    let Some(current) = files.iter().find(|file| file.is_current) else {
        crate::logging::log("tui active-logs sidecar skipped: no current log file");
        return;
    };
    let pointer = crate::logging::index::ActiveSessionPointer {
        pid,
        generation: None,
        started_at: session_started,
        current_path: current.path.clone(),
        files,
    };
    if let Err(error) = crate::logging::index::write_active_pointer(active_logs_path, &pointer) {
        crate::logging::log(format!(
            "tui active-logs sidecar write failed error={error}"
        ));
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
        let server_lease = timed_stage("start_server_lease", || self.start_server_lease())?;
        let startup_resources = StartupResources::new(server_lease);
        let prepared =
            startup_resources.prepare(|server_lease| self.prepare_runtime(server_lease))?;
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
                legacy,
                lifecycle,
                singleton,
            }
        });
        publish_active_logs_sidecar(runtime.app.context.workspace().paths());
        crate::logging::log(format!(
            "tui startup complete elapsed_ms={}",
            startup_started.elapsed().as_millis()
        ));
        Ok(runtime)
    }

    fn prepare_runtime(&mut self, server_lease: &HeartbeatWorker) -> Result<PreparedRuntime> {
        let assignment = timed_stage("prepare_assignment", || self.prepare_assignment())?;
        let terminal = timed_stage("acquire_terminal", || self.acquire_terminal())?;
        let (mut app, startup_destination) = timed_stage("build_application", || {
            self.build_application(server_lease, assignment)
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
