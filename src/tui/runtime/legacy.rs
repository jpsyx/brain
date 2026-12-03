//! The legacy sync services of a shell on a protocol 1 workspace: the
//! watcher, the periodic puller and the pull each start makes. The app
//! decides when they run (`tui/sync_engine/mode.rs`); this owns the handles
//! and applies the app's requests (M7.6 B2).

use std::sync::Arc;

use crate::sync::periodic::PeriodicPullHandle;
use crate::sync::watch::WatcherHandle;
use crate::tui::sync_engine::LegacyRequest;
use crate::workspace::CommandContext;

#[derive(Default)]
pub(super) struct LegacyServices {
    watcher: Option<WatcherHandle>,
    puller: Option<PeriodicPullHandle>,
}

impl LegacyServices {
    pub(super) fn apply(&mut self, request: LegacyRequest, command: &CommandContext) {
        match request {
            LegacyRequest::Start => self.start(command),
            LegacyRequest::Stop => {
                self.stop_puller();
                self.stop_watcher();
                crate::logging::log("legacy sync services stopped");
            }
        }
    }

    /// One detached pull, the watcher when `watch_effective`, and the
    /// periodic puller, replacing any that run.
    fn start(&mut self, command: &CommandContext) {
        self.stop_watcher();
        self.stop_puller();
        let config = crate::sync::config::SyncConfig::load(command);
        let workspace = Arc::clone(&command.workspace);
        let _ = crate::sync::trigger::spawn_detached_sync(
            &workspace,
            crate::sync::args::Direction::Pull,
        );
        self.watcher = if config.watch_effective() {
            crate::sync::watch::spawn_watcher(Arc::clone(&workspace), &config).ok()
        } else {
            None
        };
        self.puller = super::builder::periodic_pull_enabled(config.is_configured())
            .then(|| crate::sync::periodic::spawn_periodic_puller(workspace));
        crate::logging::log("legacy sync services started");
    }

    /// Each drop sends its worker a stop and joins it; the worker only
    /// waits on its channel, so this returns promptly.
    pub(super) fn stop_puller(&mut self) {
        drop(self.puller.take());
    }

    pub(super) fn stop_watcher(&mut self) {
        drop(self.watcher.take());
    }
}
