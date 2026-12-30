//! TUI-owned heartbeat and crash-recovery worker.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use anyhow::{Context, Result};

use super::{ControlRequest, ControlResponse, LeaseRegistration, ServerClient};
use crate::ownership::handle::Ownership;
use crate::server::lifecycle::{HEARTBEAT_INTERVAL, IngressId, LeaseId, ServerGeneration};

/// Injected heartbeat schedule and recovery boundary.
///
/// Production uses a monotonic interval. Lifecycle tests provide explicit
/// ticks and barriers so election races do not depend on wall-clock sleeps.
pub trait HeartbeatClock: Send + 'static {
    /// Wait until the next heartbeat is due, or return `false` after stop.
    fn wait_for_tick(&mut self, stop: &Receiver<()>) -> bool;

    /// Whether this TUI may take a new lease when its server is gone.
    fn may_register(&self) -> bool {
        true
    }

    /// Synchronization seam immediately before entering server recovery.
    fn recovery_boundary(&mut self) {}
}

struct IntervalHeartbeatClock;

impl HeartbeatClock for IntervalHeartbeatClock {
    fn wait_for_tick(&mut self, stop: &Receiver<()>) -> bool {
        matches!(
            stop.recv_timeout(HEARTBEAT_INTERVAL),
            Err(mpsc::RecvTimeoutError::Timeout)
        )
    }
}

/// Production schedule of a TUI in the ownership record. Without the record
/// nothing says what this computer protects, so a TUI that lost it takes no new
/// lease. It keeps the lease it has.
struct OwnedClock(Ownership);

impl HeartbeatClock for OwnedClock {
    fn wait_for_tick(&mut self, stop: &Receiver<()>) -> bool {
        IntervalHeartbeatClock.wait_for_tick(stop)
    }

    fn may_register(&self) -> bool {
        self.0.record_file().require_current().is_ok()
    }
}

/// Pure heartbeat response classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeartbeatDisposition {
    /// The registered generation still owns the lease.
    Current,
    /// The process or lease is missing and must be recovered.
    Recover,
}

/// Classify one heartbeat exchange for recovery.
#[must_use]
pub const fn heartbeat_disposition(response: Option<&ControlResponse>) -> HeartbeatDisposition {
    match response {
        Some(ControlResponse::Accepted {
            shutdown: false, ..
        }) => HeartbeatDisposition::Current,
        Some(_) | None => HeartbeatDisposition::Recover,
    }
}

/// A status change emitted by the background heartbeat worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeartbeatEvent {
    /// A replacement generation was elected or reused and registration resumed.
    Recovered(ServerGeneration),
    /// The latest recovery attempt failed; the next heartbeat retries.
    RecoveryFailed(String),
}

/// What the TUI and its heartbeat thread tell each other.
#[derive(Default)]
struct Link {
    /// The server does not have this TUI right now.
    lost: AtomicBool,
    /// The TUI is quitting: renew the lease, but never look for a new server.
    closing: AtomicBool,
    /// The server confirmed that it sends this TUI no more messages.
    stopped: AtomicBool,
}

impl Link {
    fn stop_ingress(
        &self,
        client: &ServerClient,
        generation: ServerGeneration,
        lease_id: LeaseId,
    ) -> Result<()> {
        client.stop_ingress(generation, lease_id)?;
        self.stopped.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Ask again on the heartbeat thread, while a quit has no confirmation yet.
    fn repeat_stop(&self, client: &ServerClient, generation: ServerGeneration, lease_id: LeaseId) {
        if !self.closing.load(Ordering::SeqCst) || self.stopped.load(Ordering::SeqCst) {
            return;
        }
        if let Err(error) = self.stop_ingress(client, generation, lease_id) {
            crate::logging::log(format!(
                "shared-server stop of new messages failed detail={}",
                crate::logging::format_error_chain(error.as_ref())
            ));
        }
    }
}

/// Background owner of one registered TUI lease.
pub struct HeartbeatWorker {
    client: ServerClient,
    registration: LeaseRegistration,
    generation: Arc<Mutex<ServerGeneration>>,
    link: Arc<Link>,
    stop: Sender<()>,
    events: Receiver<HeartbeatEvent>,
    join: Option<JoinHandle<()>>,
    unregistered: bool,
}

impl HeartbeatWorker {
    /// `start` for a TUI that is in the ownership record.
    #[must_use]
    pub(crate) fn start_owned(
        client: ServerClient,
        registration: LeaseRegistration,
        ownership: Ownership,
    ) -> Self {
        Self::start_with_clock(client, registration, OwnedClock(ownership))
    }

    /// Start renewing an already accepted registration.
    #[must_use]
    pub fn start(client: ServerClient, registration: LeaseRegistration) -> Self {
        Self::start_with_clock(client, registration, IntervalHeartbeatClock)
    }

    /// Start renewing with an injected monotonic tick source.
    #[must_use]
    pub fn start_with_clock(
        client: ServerClient,
        registration: LeaseRegistration,
        mut clock: impl HeartbeatClock,
    ) -> Self {
        let generation = Arc::new(Mutex::new(registration.generation));
        let worker_generation = Arc::clone(&generation);
        let link = Arc::new(Link::default());
        let worker_link = Arc::clone(&link);
        let worker_client = client.clone();
        let mut worker_registration = registration.clone();
        let (stop, stop_rx) = mpsc::channel();
        let (event_tx, events) = mpsc::channel();
        let join = thread::spawn(move || {
            let mut in_failure = false;
            while clock.wait_for_tick(&stop_rx) {
                let current = *worker_generation
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let response = worker_client.request(&ControlRequest::Heartbeat {
                    generation: current,
                    lease_id: worker_registration.lease_id,
                });
                if heartbeat_disposition(response.as_ref().ok()) == HeartbeatDisposition::Current {
                    worker_link.lost.store(false, Ordering::SeqCst);
                    if in_failure {
                        in_failure = false;
                        crate::logging::log("shared-server heartbeat recovered");
                    }
                    worker_link.repeat_stop(&worker_client, current, worker_registration.lease_id);
                    continue;
                }
                if !in_failure {
                    in_failure = true;
                    let detail = match &response {
                        Ok(_) => "stale-or-shutdown".to_owned(),
                        Err(error) => crate::logging::format_error_chain(error.as_ref()),
                    };
                    crate::logging::log(format!("shared-server heartbeat failed detail={detail}"));
                }
                worker_link.lost.store(true, Ordering::SeqCst);
                if worker_link.closing.load(Ordering::SeqCst) || !clock.may_register() {
                    continue;
                }
                clock.recovery_boundary();
                match recover(&worker_client, &mut worker_registration) {
                    Ok(recovered) => {
                        in_failure = false;
                        crate::logging::log("shared-server heartbeat recovery succeeded");
                        #[cfg(not(test))]
                        crate::server::lifecycle::append_event_log(
                            "brain-server heartbeat recovery succeeded",
                        );
                        // Only the server before this one can have confirmed.
                        worker_link.stopped.store(false, Ordering::SeqCst);
                        *worker_generation
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) = recovered;
                        // `stop_ingress` sets `closing` before it reads the
                        // generation, so one of the two always tells this server.
                        worker_link.repeat_stop(
                            &worker_client,
                            recovered,
                            worker_registration.lease_id,
                        );
                        worker_link.lost.store(false, Ordering::SeqCst);
                        let _ = event_tx.send(HeartbeatEvent::Recovered(recovered));
                    }
                    Err(error) => {
                        crate::logging::log(format!(
                            "shared-server heartbeat recovery failed detail={}",
                            crate::logging::format_error_chain(error.as_ref())
                        ));
                        let _ = event_tx.send(HeartbeatEvent::RecoveryFailed(error.to_string()));
                    }
                }
            }
        });
        Self {
            client,
            registration,
            generation,
            link,
            stop,
            events,
            join: Some(join),
            unregistered: false,
        }
    }

    /// Drain worker status without blocking the TUI event loop.
    pub fn poll(&self) -> impl Iterator<Item = HeartbeatEvent> + '_ {
        self.events.try_iter()
    }

    /// Accepted ingress retained from the verified registration.
    #[must_use]
    pub const fn ingress_id(&self) -> IngressId {
        self.registration.ingress_id
    }

    #[must_use]
    pub const fn lease_id(&self) -> LeaseId {
        self.registration.lease_id
    }

    /// Whether the last exchange with the server succeeded.
    #[must_use]
    pub fn registered(&self) -> bool {
        !self.link.lost.load(Ordering::SeqCst)
    }

    /// First step of a quit: take no more messages, keep the lease. Waits at
    /// most as long as one control request, 2 seconds. Without a confirmation
    /// the heartbeat thread asks again after each heartbeat that succeeds.
    ///
    /// # Errors
    ///
    /// Returns an error when the server did not confirm this first request.
    pub fn stop_ingress(&self) -> Result<()> {
        self.link.closing.store(true, Ordering::SeqCst);
        let generation = *self
            .generation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.link
            .stop_ingress(&self.client, generation, self.registration.lease_id)
            .context("stopping new messages for this TUI")
    }

    /// Stop heartbeats, then unregister. In a quit this comes after every agent
    /// has stopped.
    ///
    /// # Errors
    ///
    /// Returns the bounded unregister error after the worker has stopped.
    pub fn shutdown(&mut self) -> Result<()> {
        if self.unregistered {
            return Ok(());
        }
        let _ = self.stop.send(());
        if let Some(join) = self.join.take() {
            join.join()
                .map_err(|_| anyhow::anyhow!("heartbeat worker panicked"))?;
        }
        self.unregistered = true;
        let generation = *self
            .generation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.client
            .unregister_generation(generation, self.registration.lease_id)
            .context("unregistering the TUI lease")?;
        Ok(())
    }
}

impl Drop for HeartbeatWorker {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

fn recover(
    client: &ServerClient,
    registration: &mut LeaseRegistration,
) -> Result<ServerGeneration> {
    let record = client
        .connect_and_register(registration)
        .context("recovering and re-registering the shared brain server")?;
    Ok(record.generation)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_tui_that_lost_its_record_may_not_register_again() {
        use crate::ownership::test_support as owned;

        let home = tempfile::tempdir().unwrap();
        let ownership = owned::ownership(home.path(), "brain", true, std::process::id());
        let clock = OwnedClock(ownership.clone());
        assert!(clock.may_register());
        std::fs::remove_file(&ownership.record_file().path).unwrap();
        assert!(!clock.may_register());
    }

    #[test]
    fn a_tui_that_lost_its_witness_may_not_register_again() {
        use crate::ownership::test_support as owned;

        for loss in owned::WitnessLoss::ALL {
            let home = tempfile::tempdir().unwrap();
            let ownership = owned::ownership(home.path(), "brain", true, std::process::id());
            let clock = OwnedClock(ownership);
            let note = owned::original_witness(home.path());
            assert!(clock.may_register());
            loss.apply(home.path());
            assert!(!clock.may_register(), "{loss:?}");
            owned::restore_witness(home.path(), &note);
            assert!(clock.may_register());
        }
    }
}
