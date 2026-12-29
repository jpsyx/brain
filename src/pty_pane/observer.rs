//! Preserve process custody when a non-reaping exit observer cannot attach.

use super::{Child, ExitState, ObserverOutcome, PtyPane, shutdown};
use crate::agent::AgentError;
use std::sync::Arc;

#[derive(Debug)]
pub(super) enum ObserverError {
    Unobserved(anyhow::Error),
    #[cfg_attr(
        not(any(
            target_os = "macos",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        )),
        allow(dead_code)
    )]
    Drained(anyhow::Error),
}

impl From<anyhow::Error> for ObserverError {
    fn from(error: anyhow::Error) -> Self {
        Self::Unobserved(error)
    }
}

impl PtyPane {
    pub(super) fn retain_unobserved(
        &mut self,
        child: Box<dyn Child + Send + Sync>,
        pgid: nix::unistd::Pid,
        exit_status: Arc<ExitState>,
    ) {
        self.child_pid = child.process_id();
        self.killer = Some(child.clone_killer());
        self.child = Some(child);
        self.master = None;
        self.pinned_pgid = Some(pgid);
        self.exit_status = Some(exit_status);
        self.reap_handoff = None;
        self.group_drained = false;
        self.observer_pending = true;
    }

    pub(super) fn retry_observer(&mut self) -> Result<(), AgentError> {
        if !self.observer_pending {
            return Ok(());
        }
        let (Some(pgid), Some(status), Some(child)) = (
            self.pinned_pgid,
            self.exit_status.as_ref(),
            self.child.as_mut(),
        ) else {
            return Err(AgentError::Transport(
                "PTY observer has lost child custody".to_owned(),
            ));
        };
        match shutdown::start_leader_exit_observer(pgid, Arc::clone(status), child) {
            Ok(ObserverOutcome::Pinned { reap_handoff, .. }) => {
                self.reap_handoff = reap_handoff;
                self.observer_pending = false;
            }
            Ok(ObserverOutcome::AlreadyDrainedAndReaped) => self.forget_drained_child(),
            Err(ObserverError::Drained(error)) => {
                self.forget_drained_child();
                return Err(AgentError::Transport(format!(
                    "PTY observer reap failed: {error}"
                )));
            }
            Err(ObserverError::Unobserved(error)) => {
                return Err(AgentError::Transport(format!(
                    "PTY observer retry failed: {error}"
                )));
            }
        }
        Ok(())
    }

    fn forget_drained_child(&mut self) {
        self.exit_status = None;
        self.child = None;
        self.child_pid = None;
        self.pinned_pgid = None;
        self.killer = None;
        self.master = None;
        self.reap_handoff = None;
        self.group_drained = true;
        self.observer_pending = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Condvar, Mutex};

    #[test]
    fn a_drained_observer_failure_does_not_leave_the_transport_alive() {
        let mut pane = PtyPane::new(5, 80);
        pane.exit_status = Some(Arc::new((Mutex::new(None), Condvar::new())));
        pane.observer_pending = true;
        pane.group_drained = false;
        pane.forget_drained_child();
        assert!(
            !pane.is_alive(),
            "a failed reap has no exit event to wait for"
        );
    }
}
