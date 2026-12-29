//! Generation-bound lease mutations.

use super::{ControlRequest, ServerClient, response_decision};
use crate::server::lifecycle::{LeaseId, ServerDecision, ServerGeneration};
use crate::workspace::WorkspaceId;
use anyhow::Result;

impl ServerClient {
    /// Renew one lease against its current process generation.
    ///
    /// # Errors
    ///
    /// Returns an error when transport or lease validation fails.
    pub fn heartbeat(
        &self,
        generation: ServerGeneration,
        lease_id: LeaseId,
    ) -> Result<ServerDecision> {
        response_decision(self.request(&ControlRequest::Heartbeat {
            generation,
            lease_id,
        })?)
    }

    /// Reload persistent receiver intent into one live workspace lease.
    ///
    /// # Errors
    ///
    /// Returns an error when no shared process exists or rejects the refresh.
    pub fn refresh_enabled(&self, workspace_id: WorkspaceId) -> Result<ServerDecision> {
        let generation = self.connect_existing()?.generation;
        self.refresh_enabled_generation(generation, workspace_id)
    }

    /// Reload persistent receiver intent against an already observed process.
    ///
    /// # Errors
    ///
    /// Returns an error when the generation is stale or rejects the refresh.
    pub fn refresh_enabled_generation(
        &self,
        generation: ServerGeneration,
        workspace_id: WorkspaceId,
    ) -> Result<ServerDecision> {
        response_decision(self.request(&ControlRequest::RefreshEnabled {
            generation,
            workspace_id,
        })?)
    }

    /// Unregister one lease against an explicit generation.
    ///
    /// # Errors
    ///
    /// Returns an error when transport or lease validation fails.
    pub fn unregister_generation(
        &self,
        generation: ServerGeneration,
        lease_id: LeaseId,
    ) -> Result<ServerDecision> {
        response_decision(self.request(&ControlRequest::Unregister {
            generation,
            lease_id,
        })?)
    }

    /// Unregister one lease from the currently published generation.
    ///
    /// # Errors
    ///
    /// Returns an error when connection or unregister fails.
    pub fn unregister(&self, lease_id: LeaseId) -> Result<ServerDecision> {
        let generation = self.connect_existing()?.generation;
        self.unregister_generation(generation, lease_id)
    }

    /// Keep the lease, but take no more messages.
    ///
    /// # Errors
    ///
    /// Returns an error when the server is gone, stale, or rejects it.
    pub fn stop_ingress(
        &self,
        generation: ServerGeneration,
        lease_id: LeaseId,
    ) -> Result<ServerDecision> {
        response_decision(self.request(&ControlRequest::StopIngress {
            generation,
            lease_id,
        })?)
    }
}
