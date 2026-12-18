//! Bounded, cancellable background launch preparation polled without blocking
//! the TUI event loop.

#[cfg(test)]
use std::sync::mpsc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::thread::JoinHandle;
#[cfg(test)]
use std::thread;

use crate::agent::{AgentError, command_probe::CancelToken};

/// A single in-flight controller preparation owned by a UI or receiver state machine.
pub(crate) struct PendingLaunch<T> {
    generation: u64,
    cancel: CancelToken,
    result: Receiver<Result<T, AgentError>>,
    worker: Option<JoinHandle<()>>,
    settled: bool,
}

impl<T: Send + 'static> PendingLaunch<T> {
    /// Start one cancellable preparation task on a dedicated worker thread.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn spawn(
        generation: u64,
        cancel: CancelToken,
        task: impl FnOnce(CancelToken) -> Result<T, AgentError> + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::sync_channel(1);
        let worker_cancel = cancel.clone();
        let worker = thread::spawn(move || {
            let outcome = task(worker_cancel);
            let _ = tx.send(outcome);
        });
        Self {
            generation,
            cancel,
            result: rx,
            worker: Some(worker),
            settled: false,
        }
    }

    #[must_use]
    pub(crate) const fn generation(&self) -> u64 {
        self.generation
    }

    /// Signal cancellation to any in-flight probes without blocking the caller.
    pub(crate) fn cancel(&self) {
        self.cancel.cancel();
    }

    /// Nonblocking poll for the prepared result. Returns `None` while still in flight.
    pub(crate) fn try_poll(&mut self) -> Option<Result<T, AgentError>> {
        if self.settled {
            return None;
        }
        match self.result.try_recv() {
            Ok(outcome) => {
                self.settled = true;
                self.reap_finished_worker();
                Some(outcome)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.settled = true;
                self.reap_finished_worker();
                Some(Err(AgentError::ContextMismatch))
            }
        }
    }

    fn reap_finished_worker(&mut self) {
        if let Some(handle) = self.worker.take()
            && handle.is_finished()
        {
            let _ = handle.join();
        }
    }
}

impl<T> Drop for PendingLaunch<T> {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn try_poll_returns_immediately_while_worker_is_blocked_and_delivers_after_release() {
        let gate = Arc::new(Barrier::new(2));
        let worker_gate = Arc::clone(&gate);
        let mut pending = PendingLaunch::spawn(7, CancelToken::new(), move |_cancel| {
            worker_gate.wait();
            Ok(42usize)
        });
        assert_eq!(pending.generation(), 7);

        let started = Instant::now();
        assert!(pending.try_poll().is_none(), "poll must not block on worker");
        assert!(
            started.elapsed() < Duration::from_millis(50),
            "poll took too long"
        );

        gate.wait();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut outcome = None;
        while Instant::now() < deadline {
            if let Some(result) = pending.try_poll() {
                outcome = Some(result);
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(outcome, Some(Ok(42)));
        assert!(pending.try_poll().is_none(), "settled poll returns None");
    }

    #[test]
    fn cancel_signals_token_and_panicking_worker_returns_context_mismatch() {
        let token = CancelToken::new();
        let pending: PendingLaunch<()> = PendingLaunch::spawn(1, token.clone(), |_cancel| {
            panic!("simulated worker panic");
        });
        pending.cancel();
        assert!(token.is_cancelled());

        let mut pending = pending;
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut outcome = None;
        while Instant::now() < deadline {
            if let Some(result) = pending.try_poll() {
                outcome = Some(result);
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(outcome, Some(Err(AgentError::ContextMismatch)));
    }
}
