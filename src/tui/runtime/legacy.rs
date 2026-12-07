//! The legacy sync services of a shell on a protocol 1 workspace: the
//! watcher, the periodic puller and the pull each start makes. The app
//! decides when they run (`tui/sync_engine/mode.rs`); this owns the handles
//! and applies the app's requests (M7.6 B2). The caller is the TUI's tick,
//! so nothing here waits: the watcher, whose build scans the whole root on
//! macOS, is built on a helper thread and installed once it is ready.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use anyhow::Result;

use crate::sync::config::SyncConfig;
use crate::sync::periodic::PeriodicPullHandle;
use crate::sync::watch::WatcherHandle;
use crate::tui::sync_engine::LegacyRequest;
use crate::workspace::{CommandContext, WorkspaceContext};

/// What starting the legacy services does; injectable so a test can hold
/// the watcher's build.
pub(super) trait LegacyStarts: Send + Sync {
    /// The one detached pull a start makes.
    fn pull(&self, workspace: &WorkspaceContext);
    /// Builds the watcher. On macOS this scans the whole root.
    fn watcher(
        &self,
        workspace: Arc<WorkspaceContext>,
        config: &SyncConfig,
    ) -> Result<WatcherHandle>;
    fn puller(&self, workspace: Arc<WorkspaceContext>) -> PeriodicPullHandle;
}

struct SystemLegacyStarts;

impl LegacyStarts for SystemLegacyStarts {
    fn pull(&self, workspace: &WorkspaceContext) {
        if crate::sync::trigger::spawn_detached_sync(workspace, crate::sync::args::Direction::Pull)
            .is_none()
        {
            crate::logging::log("legacy sync startup pull spawn failed");
        }
    }

    fn watcher(
        &self,
        workspace: Arc<WorkspaceContext>,
        config: &SyncConfig,
    ) -> Result<WatcherHandle> {
        crate::sync::watch::spawn_watcher(workspace, config)
    }

    fn puller(&self, workspace: Arc<WorkspaceContext>) -> PeriodicPullHandle {
        crate::sync::periodic::spawn_periodic_puller(workspace)
    }
}

pub(super) struct LegacyServices {
    starts: Arc<dyn LegacyStarts>,
    /// A watcher still building. Dropping it stops one that arrives later:
    /// its send fails, or it is dropped with the channel.
    building: Option<Receiver<WatcherHandle>>,
    watcher: Option<WatcherHandle>,
    puller: Option<PeriodicPullHandle>,
}

impl Default for LegacyServices {
    fn default() -> Self {
        Self::with_starts(Arc::new(SystemLegacyStarts))
    }
}

impl LegacyServices {
    pub(super) fn with_starts(starts: Arc<dyn LegacyStarts>) -> Self {
        Self {
            starts,
            building: None,
            watcher: None,
            puller: None,
        }
    }

    pub(super) fn apply(&mut self, request: LegacyRequest, command: &CommandContext) {
        match request {
            LegacyRequest::Start => {
                let config = SyncConfig::load(command);
                self.start(Arc::clone(&command.workspace), &config);
            }
            LegacyRequest::Stop => self.stop(),
        }
    }

    /// One detached pull, the watcher when `watch_effective` (built on a
    /// helper thread), and the periodic puller, replacing any that run.
    fn start(&mut self, workspace: Arc<WorkspaceContext>, config: &SyncConfig) {
        self.stop_watcher();
        self.stop_puller();
        self.starts.pull(&workspace);
        if config.watch_effective() {
            self.building = Some(build_watcher(
                Arc::clone(&self.starts),
                Arc::clone(&workspace),
                config.clone(),
            ));
        }
        self.puller = super::builder::periodic_pull_enabled(config.is_configured())
            .then(|| self.starts.puller(workspace));
        crate::logging::log("legacy sync services started");
    }

    fn stop(&mut self) {
        self.stop_puller();
        self.stop_watcher();
        crate::logging::log("legacy sync services stopped");
    }

    /// Installs a watcher whose build finished; never waits for one that
    /// has not.
    pub(super) fn settle(&mut self) {
        let Some(building) = self.building.as_ref() else {
            return;
        };
        match building.try_recv() {
            Ok(watcher) => {
                self.watcher = Some(watcher);
                self.building = None;
                crate::logging::log("legacy sync watcher ready");
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                crate::logging::log("legacy sync watcher build disconnected");
                self.building = None;
            }
        }
    }

    #[cfg(test)]
    const fn watching(&self) -> bool {
        self.watcher.is_some()
    }

    /// Each drop sends its worker a stop and joins it; the worker only
    /// waits on its channel, so this returns promptly.
    pub(super) fn stop_puller(&mut self) {
        drop(self.puller.take());
    }

    pub(super) fn stop_watcher(&mut self) {
        self.building = None;
        drop(self.watcher.take());
    }
}

/// Builds the watcher on a helper thread and hands it back. A build that
/// fails is logged; one nobody waits for any more is dropped, which stops
/// it.
fn build_watcher(
    starts: Arc<dyn LegacyStarts>,
    workspace: Arc<WorkspaceContext>,
    config: SyncConfig,
) -> Receiver<WatcherHandle> {
    let (sender, receiver) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("brain-legacy-watcher-build".to_owned())
        .spawn(move || match starts.watcher(workspace, &config) {
            Ok(watcher) => {
                if sender.send(watcher).is_err() {
                    crate::logging::log(
                        "legacy sync watcher build finished after stop; dropping watcher",
                    );
                }
            }
            Err(error) => {
                crate::logging::log(format!("legacy sync watcher could not start: {error:#}"));
            }
        });
    if let Err(error) = spawned {
        crate::logging::log(format!(
            "legacy sync watcher build spawn failed error={error}"
        ));
    }
    receiver
}

#[cfg(test)]
mod tests;
