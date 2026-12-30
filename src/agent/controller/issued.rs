//! A spawn can leave a live child even on failure. Keep its controller outside
//! the worker stack and recover it on every outcome, including unwinding.

use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::thread::{Builder, JoinHandle};

use super::{AgentController, preparation::PreparedLaunch};
use crate::agent::{AgentError, AgentSession, CancelToken, WatchedLaunch};

/// A hook can bind before the UI acknowledges the spawn. Freeze its exact
/// receipt on grant revocation, before shutdown removes the private bundle.
#[derive(Default)]
pub(crate) struct IssuedBinding(Arc<OnceLock<Option<AgentSession>>>);

impl IssuedBinding {
    pub(crate) fn session(&self) -> Option<&AgentSession> {
        self.0.get().and_then(Option::as_ref)
    }
}

pub(super) struct BindingCapture {
    launch: WatchedLaunch,
    destination: Weak<OnceLock<Option<AgentSession>>>,
}

impl BindingCapture {
    pub(super) fn capture(&self) {
        // Adoption drops the destination. Only rejected spawns need this read.
        if let Some(slot) = self.destination.upgrade() {
            slot.get_or_init(|| {
                let proof = self.launch.bound()?;
                AgentSession::new(proof.conversation.native_id).ok()
            });
        }
    }
}

#[must_use]
pub(crate) struct IssuedSpawn {
    controller: Arc<Mutex<AgentController>>,
    worker: std::io::Result<JoinHandle<Result<(), AgentError>>>,
    cancel: CancelToken,
}

impl AgentController {
    /// An unadopted Main must release its launch, never reserve a failed attempt.
    pub(crate) fn reject_unadopted_spawn(&mut self) {
        if let Some(lease) = self.active_lease.as_mut() {
            lease.mark_failed();
        }
    }

    pub(crate) fn issue_spawn(self, mut prepared: PreparedLaunch) -> (IssuedSpawn, IssuedBinding) {
        let binding = IssuedBinding::default();
        if let (Some(ownership), Some(bundle)) = (&self.ownership, prepared.bundle.as_mut()) {
            bundle.binding_capture = Some(BindingCapture {
                launch: WatchedLaunch {
                    tui_id: ownership.tui_id(),
                    nonce: bundle.launch_nonce().to_owned(),
                    frontend: self.kind(),
                    lifecycle_dir: bundle.lifecycle_dir().to_path_buf(),
                },
                destination: Arc::downgrade(&binding.0),
            });
        }
        let cancel = prepared.cancel.clone();
        let controller = Arc::new(Mutex::new(self));
        let work = Arc::clone(&controller);
        let worker = Builder::new()
            .spawn(move || spawn_issued(&mut work.lock().expect("new spawn controller"), prepared));
        (
            IssuedSpawn {
                controller,
                worker,
                cancel,
            },
            binding,
        )
    }
}

fn spawn_issued(
    controller: &mut AgentController,
    prepared: PreparedLaunch,
) -> Result<(), AgentError> {
    controller.spawn_prepared(prepared)
}

impl IssuedSpawn {
    pub(crate) fn cancel(&self) {
        self.cancel.cancel();
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.worker.as_ref().map_or(true, JoinHandle::is_finished)
    }

    /// Called only after is_finished or during ordered shutdown.
    pub(crate) fn finish(self) -> (AgentController, Result<(), AgentError>) {
        let (controller, result) = self.finish_worker();
        (
            controller,
            result
                .unwrap_or_else(|_| Err(AgentError::Transport("agent spawn worker failed".into()))),
        )
    }

    /// A panic can follow a partial spawn. A receiver must never replay it
    /// as an ordinary preparation error, even after a successful stop.
    pub(crate) fn finish_worker(
        self,
    ) -> (AgentController, std::thread::Result<Result<(), AgentError>>) {
        let result = match self.worker {
            Ok(worker) => worker.join(),
            Err(error) => Ok(Err(AgentError::Transport(format!(
                "could not start agent spawn worker: {error}"
            )))),
        };
        let controller = Arc::into_inner(self.controller)
            .expect("the joined worker was the only other controller owner")
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (controller, result)
    }
}
