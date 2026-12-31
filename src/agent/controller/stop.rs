//! Stop one launch: revoke its grant, end its agent, then give up its custody.

use super::{
    AgentController,
    bundle::{
        LaunchBundle,
        grant::{GrantError, GrantWait},
    },
};
use crate::agent::AgentError;
use crate::ownership::schema::RecordError;

/// How far the current launch has been stopped. A retry resumes from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StopState {
    /// The agent may be running.
    Running,
    /// The agent is gone, but its bundle or lease is still held.
    AgentStopped,
    Complete,
}

impl AgentController {
    /// Whether this controller still holds an unstopped post-spawn failed-shutdown
    /// bundle that blocks duplicate launches and DB release until `shutdown()` succeeds.
    #[must_use]
    pub(crate) fn has_pending_cleanup(&self) -> bool {
        self.active_bundle
            .as_ref()
            .is_some_and(LaunchBundle::is_cleanup_pending)
            || (self.active_lease.is_some() && self.active_bundle.is_none())
    }

    /// Whether the last interactive stop found the grant's lock held. The grant
    /// can still be valid then, and a write to the workspace would wait.
    #[must_use]
    pub(crate) const fn grant_lock_was_busy(&self) -> bool {
        self.grant_lock_busy
    }

    /// Shut down the active child through its transport.
    pub fn shutdown(&mut self) -> Result<(), AgentError> {
        self.shutdown_with(false).map(|_| ())
    }

    /// Try an interactive stop. `false` retains custody for an automatic retry.
    pub(crate) fn shutdown_interactive(&mut self) -> Result<bool, AgentError> {
        self.shutdown_with(true)
    }

    fn shutdown_with(&mut self, immediate: bool) -> Result<bool, AgentError> {
        self.grant_lock_busy = false;
        if self.stop == StopState::Running && !self.stop_agent(immediate)? {
            return Ok(false);
        }
        if self.stop == StopState::AgentStopped && !self.release_custody(immediate)? {
            return Ok(false);
        }
        if !immediate && let Some(ownership) = &self.ownership {
            ownership.retry_abandoned()?;
        }
        self.stop = StopState::Complete;
        Ok(true)
    }

    /// Revoke the grant, then end the agent. `false` leaves the agent running:
    /// it must not be stopped while its hooks could still publish.
    fn stop_agent(&mut self, immediate: bool) -> Result<bool, AgentError> {
        let revoked = self
            .active_bundle
            .as_ref()
            .map_or(Ok(()), |bundle| bundle.try_revoke_grant(wait(immediate)));
        let revoke_err = match revoked {
            Ok(()) => None,
            Err(error @ GrantError::Busy(_)) if immediate => {
                return self.retain_bundle(error, immediate);
            }
            Err(error) => Some(error),
        };
        let frontend = self.frontend.kind().as_str();
        let started = std::time::Instant::now();
        if let Some(lease) = self.active_lease.as_ref() {
            let stopping = if immediate {
                lease.try_mark_stopping()
            } else {
                lease.mark_stopping()
            };
            if let Err(error) = stopping {
                if immediate && matches!(error, RecordError::Busy) {
                    self.mark_bundle_pending();
                    return revoke_err.map_or(Ok(false), |error| Err(error.into()));
                }
                crate::logging::log(format!("ownership record missed a stop: {error:?}"));
            }
        }
        let transport_result = self.transport.shutdown();
        let elapsed_ms = started.elapsed().as_millis();
        match &transport_result {
            Ok(()) => crate::logging::log(format!(
                "agent shutdown ok frontend={frontend} elapsed_ms={elapsed_ms}"
            )),
            Err(error) => crate::logging::log(format!(
                "agent shutdown failed frontend={frontend} elapsed_ms={elapsed_ms} error={error}"
            )),
        }
        if let Err(error) = transport_result {
            self.mark_bundle_pending();
            return Err(error);
        }
        self.stop = StopState::AgentStopped;
        revoke_err.map_or(Ok(true), |error| self.retain_bundle(error, immediate))
    }

    /// Remove the stopped agent's bundle, then its claim. `false` keeps what is left.
    fn release_custody(&mut self, immediate: bool) -> Result<bool, AgentError> {
        if let Some(bundle) = self.active_bundle.take()
            && let Err(retained) = bundle.try_confirm_exit_and_cleanup(wait(immediate))
        {
            let (bundle, error) = *retained;
            self.active_bundle = Some(bundle);
            return self.retain_bundle(error, immediate);
        }
        if let Some(lease) = self.active_lease.as_mut() {
            let confirmed = if immediate {
                lease.try_confirm_exit()
            } else {
                lease.confirm_exit()
            };
            match confirmed {
                Err(RecordError::Busy) if immediate => return Ok(false),
                Ok(()) | Err(RecordError::Damaged(_) | RecordError::Lost) => {
                    self.active_lease = None;
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(true)
    }

    /// Keep the exact launch for a retry. A held lock is not a failure when this
    /// stop could not wait for it.
    fn retain_bundle(&mut self, error: GrantError, immediate: bool) -> Result<bool, AgentError> {
        self.mark_bundle_pending();
        if immediate && matches!(error, GrantError::Busy(_)) {
            self.grant_lock_busy = true;
            return Ok(false);
        }
        Err(error.into())
    }

    const fn mark_bundle_pending(&mut self) {
        if let Some(bundle) = self.active_bundle.as_mut() {
            bundle.mark_cleanup_pending();
        }
    }
}

const fn wait(immediate: bool) -> GrantWait {
    if immediate {
        GrantWait::Immediate
    } else {
        GrantWait::Waiting
    }
}
