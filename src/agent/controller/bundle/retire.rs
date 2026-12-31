//! Revoke a launch's grant and remove its bundle once its agent is gone.

use super::{
    LaunchBundle,
    cleanup::remove_bundle_safely,
    grant::{self, GrantError, GrantWait},
    owner::{SpawnState, write_owner_record_verified},
};
use crate::agent::AgentError;

impl LaunchBundle {
    /// Atomically unlink `lifecycle/grant.json` inside `state_db`'s SQLite
    /// `BEGIN IMMEDIATE` boundary before bundle cleanup or reuse.
    pub(crate) fn revoke_grant(&self) -> Result<(), AgentError> {
        self.try_revoke_grant(GrantWait::Waiting)
            .map_err(AgentError::from)
    }

    /// Revoke the grant, telling a held lock apart from a real failure.
    pub(crate) fn try_revoke_grant(&self, wait: GrantWait) -> Result<(), GrantError> {
        grant::revoke_grant_serialized(self.state_db.as_deref(), &self.grant_target(), wait)?;
        if let Some(capture) = &self.binding_capture {
            capture.capture();
        }
        Ok(())
    }

    /// Revoke the grant, mark the child as confirmed exited, and remove the
    /// bundle safely. On any failure, returns `Err((self, error))` so the caller
    /// retains `owner.lock` and cleanup ownership.
    pub(crate) fn confirm_exit_and_cleanup(self) -> Result<(), Box<(Self, AgentError)>> {
        self.try_confirm_exit_and_cleanup(GrantWait::Waiting)
            .map_err(|retained| {
                let (bundle, error) = *retained;
                Box::new((bundle, error.into()))
            })
    }

    /// The same cleanup, telling a held lock apart from a real failure.
    pub(crate) fn try_confirm_exit_and_cleanup(
        mut self,
        wait: GrantWait,
    ) -> Result<(), Box<(Self, GrantError)>> {
        if let Err(error) = self.try_revoke_grant(wait) {
            return Err(Box::new((self, error)));
        }
        self.record.spawn = SpawnState::Exited;
        match write_owner_record_verified(&self.root, self.bundle_id, &self.record) {
            Ok(true) => {}
            // Externally removed bundle_root converges cleanly (PROD-N1).
            Ok(false) => return Ok(()),
            Err(error) => return Err(Box::new((self, error.into()))),
        }
        if let Err(error) = remove_bundle_safely(&self.root, self.bundle_id) {
            return Err(Box::new((self, error.into())));
        }
        Ok(())
    }

    /// Clean up a bundle that never entered spawn (e.g., pre-spawn failure/cancel).
    pub(crate) fn cleanup_before_spawn(self) -> Result<(), AgentError> {
        let _ = self.revoke_grant();
        remove_bundle_safely(&self.root, self.bundle_id)
    }
}
