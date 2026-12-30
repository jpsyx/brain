use super::*;

struct HeldTransport {
    inner: Box<dyn AgentTransport>,
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}

impl AgentTransport for HeldTransport {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        self.inner.spawn(spec)?;
        self.entered.send(()).unwrap();
        self.release
            .recv_timeout(Duration::from_secs(5))
            .expect("transport interrupted");
        Ok(())
    }
    fn send(&mut self, input: InputSequence) -> Result<(), AgentError> {
        self.inner.send(input)
    }
    fn is_alive(&self) -> bool {
        self.inner.is_alive()
    }
    fn snapshot(&self) -> String {
        self.inner.snapshot()
    }
    fn shutdown(&mut self) -> Result<(), AgentError> {
        self.inner.shutdown()
    }
}

fn during_transport(mut check: impl FnMut(Fixture<'_>, mpsc::Sender<()>)) {
    for kind in AgentKind::ALL {
        for channel in [Channel::Email, Channel::Sms] {
            let (entered, entry) = mpsc::channel();
            let (release, wait) = mpsc::channel();
            with_prepared(
                kind,
                channel,
                |transport| {
                    Box::new(HeldTransport {
                        inner: transport.transport(),
                        entered,
                        release: wait,
                    })
                },
                |mut f| {
                    f.app.tick_receiver();
                    entry.recv_timeout(Duration::from_secs(5)).unwrap();
                    check(f, release);
                },
            );
        }
    }
}

#[test]
fn ticks_renew_the_original_claim_without_launching_a_second_time() {
    during_transport(|mut f, release| {
        let saved = f.registration().unwrap();
        f.clock.advance(Duration::from_secs(24));
        f.app.tick_receiver();
        f.clock.advance(Duration::from_secs(24));
        release.send(()).unwrap();
        f.wait_for_worker();
        f.app.tick_receiver();
        let active = f.app.receiver.active_durable_run().unwrap();
        assert_eq!(active.attribution.instance(), saved);
        assert_eq!(f.transport.launch_specs().len(), 1);
        f.app.shutdown_receiver_runtime();
        assert!(f.mine.leave().unwrap().is_empty());
    });
}

#[test]
fn close_after_transport_entry_keeps_the_fence_until_the_worker_returns() {
    during_transport(|mut f, release| {
        let outcome = f.app.close_receiver_tab(f.handle);
        f.app.tick_receiver();
        let before = f.transport.shutdowns();
        release.send(()).unwrap();
        assert_eq!(outcome, ReceiverCloseOutcome::CleanupRetrying);
        assert_eq!(before, 0);
        f.assert_fenced();
        f.drain();
        f.assert_canceled();
        assert_eq!(f.transport.launch_specs().len(), 1);
    });
}

#[test]
fn a_panic_after_transport_entry_never_replays_or_releases_an_unconfirmed_child() {
    during_transport(|mut f, release| {
        drop(release);
        f.wait_for_worker();
        f.transport.fail_next_shutdown("still running");
        f.app.tick_receiver();
        assert_eq!(f.transport.shutdowns(), 1);
        assert!(f.registration().is_some());
        assert_eq!(owned_launches(f.temporary).len(), 1);
        assert!(f.app.receiver.is_spawned_recovery_pending());
        f.clock.advance(Duration::from_secs(125));
        f.drain();
        assert_eq!(f.transport.shutdowns(), 2);
        assert_eq!(f.transport.launch_specs().len(), 1);
        assert_eq!(delivery_rows(&f.app, f.accepted.job_id()).len(), 1);
    });
}

#[test]
fn a_reconciled_expiry_attaches_the_exact_effect_without_acknowledging_a_live_child() {
    during_transport(|mut f, release| {
        f.clock.advance(Duration::from_secs(125));
        let effect =
            f.db.reconcile_next_receiver_job(f.clock.unix_ms())
                .unwrap()
                .unwrap();
        assert_eq!(effect.cleanup_session_id(), Some(f.native.as_str()));
        f.app.tick_receiver();
        f.assert_fenced();
        assert_eq!(f.transport.shutdowns(), 0);
        release.send(()).unwrap();
        f.wait_for_worker();
        // A configured command may have stopped its child in the worker
        // during its post-spawn cancellation check.
        let worker_stops = f.transport.shutdowns();
        f.app
            .receiver
            .inject_cleanup_failure(ReceiverCleanupBoundary::Shutdown);
        f.app
            .receiver
            .inject_cleanup_failure(ReceiverCleanupBoundary::Acknowledgement);
        f.app.tick_receiver();
        let pending = f.app.receiver.spawned_recovery_durable_run().unwrap();
        assert!(
            matches!(&pending.cleanup_authority, crate::tui::receiver::ReceiverCleanupAuthority::Exact(actual) if *actual == effect)
        );
        f.assert_fenced();
        assert_eq!(f.transport.shutdowns(), worker_stops);
        f.drain();
        assert_eq!(f.transport.shutdowns() - worker_stops, 1);
        assert_eq!(f.transport.launch_specs().len(), 1);
    });
}
