//! Five-minute downstream reconciliation for long-running shells.

use std::sync::mpsc;
use std::time::Duration;

pub const PULL_INTERVAL: Duration = Duration::from_secs(5 * 60);

pub struct PeriodicPullHandle {
    stop: mpsc::Sender<()>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Drop for PeriodicPullHandle {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            crate::logging::log("sync periodic: the pull thread panicked while stopping");
        }
    }
}

#[must_use]
pub fn spawn_periodic_puller_with<F>(interval: Duration, on_fire: F) -> PeriodicPullHandle
where
    F: Fn() + Send + 'static,
{
    let (stop, receiver) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        while receiver.recv_timeout(interval).is_err() {
            on_fire();
        }
    });
    PeriodicPullHandle {
        stop,
        worker: Some(worker),
    }
}

#[must_use]
pub fn spawn_periodic_puller(
    workspace: std::sync::Arc<crate::workspace::WorkspaceContext>,
) -> PeriodicPullHandle {
    spawn_periodic_puller_with(PULL_INTERVAL, move || {
        match crate::sync::trigger::spawn_detached_sync(
            &workspace,
            crate::sync::args::Direction::Pull,
        ) {
            Some(pid) => crate::logging::log(format!(
                "sync periodic: spawned a detached pull pid={pid} for {}",
                workspace.name().as_str()
            )),
            None => crate::logging::log(format!(
                "sync periodic: no detached pull could be spawned for {}",
                workspace.name().as_str()
            )),
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn configured_shell_pulls_every_five_minutes_until_its_handle_is_dropped() {
        assert_eq!(super::PULL_INTERVAL, Duration::from_secs(5 * 60));
        let (fired_tx, fired_rx) = mpsc::channel();
        let handle = super::spawn_periodic_puller_with(Duration::from_millis(1), move || {
            fired_tx.send(()).expect("observe periodic pull");
        });

        fired_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("periodic pull never fired");
        drop(handle);

        assert!(
            fired_rx.recv_timeout(Duration::from_millis(20)).is_err(),
            "dropping the shell-owned handle must stop future pulls"
        );
    }

    /// The TUI drops these handles on its UI thread when the binding
    /// changes (M7.6 B2): the drop returns once the stop is sent, without
    /// waiting for the interval.
    #[test]
    fn dropping_the_legacy_handles_returns_after_stop() {
        const LIVENESS: Duration = Duration::from_secs(30);
        let handle = super::spawn_periodic_puller_with(Duration::from_secs(3600), || {});
        let (dropped_tx, dropped_rx) = mpsc::channel();
        std::thread::spawn(move || {
            drop(handle);
            let _ = dropped_tx.send(());
        });
        dropped_rx
            .recv_timeout(LIVENESS)
            .expect("dropping the puller returned");
    }
}
