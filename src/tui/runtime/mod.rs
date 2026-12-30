//! Process-lifetime TUI execution, recurring work, and teardown ownership.

use anyhow::Result;

use crate::server::control::HeartbeatWorker;
use crate::startup_migration::live::LiveGuard;
use crate::tui::draw::draw;
use crate::tui::singleton::Guard;
use crate::tui::{App, TuiExit, TuiLaunch};

mod active_logs;
pub(super) mod builder;
mod legacy;
mod ownership;
mod shutdown;
pub(crate) mod terminal;
pub(super) mod tick;

use self::builder::RuntimeBuilder;
use self::legacy::LegacyServices;
use self::shutdown::{RuntimeLifecycle, ShutdownStage};
use self::terminal::TerminalSession;

pub(crate) struct TuiRuntime {
    terminal: TerminalSession,
    app: App,
    server_lease: Option<HeartbeatWorker>,
    ownership: Option<crate::ownership::handle::Ownership>,
    legacy: LegacyServices,
    lifecycle: RuntimeLifecycle,
    // Declared before `singleton` so both release only after orderly shutdown.
    _live: LiveGuard,
    // Declared last so Rust drops the singleton after every other field.
    singleton: Guard,
}

impl TuiRuntime {
    pub(crate) fn start(launch: TuiLaunch) -> Result<Self> {
        RuntimeBuilder::new(launch).start()
    }

    #[cfg(test)]
    pub(crate) fn for_test(app: App, home: &std::path::Path) -> Result<Self> {
        let workspace = app.context.workspace().clone();
        let singleton = Guard::acquire(&workspace)?;
        let live = LiveGuard::register_tui(home, workspace.id(), workspace.name().as_str())?;
        let mut lifecycle = RuntimeLifecycle::new();
        for stage in [
            shutdown::AcquisitionStage::WorkspaceSingleton,
            shutdown::AcquisitionStage::Ownership,
            shutdown::AcquisitionStage::ServerLease,
            shutdown::AcquisitionStage::Terminal,
            shutdown::AcquisitionStage::Application,
            shutdown::AcquisitionStage::BackgroundServices,
        ] {
            lifecycle.record_acquired(stage)?;
        }
        Ok(Self {
            terminal: TerminalSession::noop_for_test(),
            ownership: app.context.ownership(),
            app,
            server_lease: None,
            legacy: LegacyServices::default(),
            lifecycle,
            _live: live,
            singleton,
        })
    }

    #[cfg(test)]
    pub(crate) fn set_server_lease_for_test(&mut self, server_lease: HeartbeatWorker) {
        self.server_lease = Some(server_lease);
    }

    /// Runs the TUI event loop until the user quits or requests an in-place restart.
    pub(crate) fn run(&mut self) -> Result<TuiExit> {
        crate::tui::event_loop::event_loop(self)
    }

    pub(super) fn tick(&mut self) {
        if let Some(server_lease) = self.server_lease.as_ref() {
            tick::tick(&mut self.app, server_lease);
        }
        if let Some(request) = self.app.take_legacy_request() {
            self.legacy.apply(request, self.app.context.command());
        }
        self.legacy.settle();
    }

    pub(super) fn draw(&mut self) -> Result<()> {
        let terminal = &mut self.terminal;
        let app = &mut self.app;
        if let Err(error) = terminal.terminal_mut().draw(|frame| draw(frame, app)) {
            crate::logging::log(format!(
                "tui draw failed error={}",
                crate::logging::format_error_chain(&error)
            ));
            return Err(error.into());
        }
        Ok(())
    }

    pub(super) const fn app_mut(&mut self) -> &mut App {
        &mut self.app
    }

    pub(crate) fn shutdown(&mut self) -> Result<()> {
        let stages = self.lifecycle.begin_shutdown();
        if stages.is_empty() {
            return Ok(());
        }
        let shutdown_started = std::time::Instant::now();
        crate::logging::log("tui shutdown start");
        let mut terminal_result = Ok(());
        let mut settlement_errors: Vec<String> = Vec::new();
        for stage in stages {
            let stage_started = std::time::Instant::now();
            match stage {
                ShutdownStage::StopIngress => {
                    if let Some(server_lease) = self.server_lease.as_ref()
                        && let Err(error) = server_lease.stop_ingress()
                    {
                        // Without a server no message can arrive either. With
                        // one, the next heartbeat asks again.
                        crate::logging::log(format!("ingress was not stopped: {error:#}"));
                    }
                }
                ShutdownStage::StopServerLease => {
                    if let Some(mut server_lease) = self.server_lease.take()
                        && let Err(error) = server_lease.shutdown()
                    {
                        crate::logging::log(format!(
                            "shared-server lease unregister failed: {error:#}"
                        ));
                    }
                }
                ShutdownStage::ShutdownReceiverRuntime => {
                    self.app.shutdown_receiver_runtime();
                }
                ShutdownStage::ShutdownAgentControllers => {
                    for error in self.app.shutdown_agent_controllers() {
                        crate::logging::log(format!("agent controller shutdown failed: {error}"));
                        settlement_errors.push(format!("agent controller shutdown: {error}"));
                    }
                }
                ShutdownStage::StopPeriodicPuller => self.legacy.stop_puller(),
                ShutdownStage::StopWatcher => self.legacy.stop_watcher(),
                ShutdownStage::ReleaseSyncLease => self.app.release_sync_lease(),
                ShutdownStage::ReleaseSessionLocks => {
                    if let Err(error) = self.app.release_manual_session_locks() {
                        crate::logging::log(format!("session lock release failed: {error:#}"));
                        settlement_errors.push(format!("session lock release: {error:#}"));
                    }
                }
                ShutdownStage::LeaveOwnership => {
                    if let Some(text) = self.ownership.as_ref().and_then(ownership::leave) {
                        settlement_errors.push(text);
                    }
                }
                ShutdownStage::RestoreTerminal => terminal_result = self.terminal.restore(),
            }
            crate::logging::log(format!(
                "tui shutdown stage={stage:?} elapsed_ms={}",
                stage_started.elapsed().as_millis()
            ));
        }
        crate::logging::set_on_session_change(None);
        crate::logging::index::remove_active_pointer(
            &crate::logging::index::workspace_active_logs_path(
                self.app.context.workspace().paths(),
            ),
        );
        if let Err(error) = &terminal_result {
            crate::logging::log(format!(
                "tui shutdown terminal restore failed error={}",
                crate::logging::format_error_chain(error.as_ref())
            ));
        }
        crate::logging::log(format!(
            "tui shutdown complete elapsed_ms={}",
            shutdown_started.elapsed().as_millis()
        ));
        terminal_result?;
        anyhow::ensure!(
            settlement_errors.is_empty(),
            "tui shutdown incomplete: {}",
            settlement_errors.join("; ")
        );
        Ok(())
    }
}

impl Drop for TuiRuntime {
    fn drop(&mut self) {
        if let Err(error) = self.shutdown() {
            crate::logging::log(format!(
                "best-effort TUI runtime shutdown failed: {error:#}"
            ));
        }
        debug_assert!(self.lifecycle.singleton_held());
        self.lifecycle.begin_drop();
        let _ = &self.singleton;
    }
}
