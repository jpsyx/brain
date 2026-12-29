//! What a registered TUI may change besides its lease, and who is registered.

use std::time::Instant;

use anyhow::Result;

use super::ControlServer;
use crate::server::control::{ControlResponse, codec};
use crate::server::lifecycle::{LeaseId, LiveTui, ServerDecision, ServerGeneration};

impl ControlServer {
    pub(super) fn stop_ingress(
        &mut self,
        lease_id: LeaseId,
        now: Instant,
        deadline: Instant,
    ) -> Result<ServerDecision> {
        for admission in self.admissions_for_lease(lease_id) {
            if !admission.revoke_or_wait_until(deadline, &Instant::now) {
                anyhow::bail!("shared-server control request deadline elapsed");
            }
        }
        self.leases.stop_ingress(lease_id, now)?;
        crate::logging::log("shared-server control op=stop-ingress");
        Ok(ServerDecision::KeepRunning)
    }
}

/// A list too long for one frame is left out. Status then has the ownership
/// record alone.
pub(super) fn response(generation: ServerGeneration, tuis: Vec<LiveTui>) -> ControlResponse {
    let full = ControlResponse::LiveTuis {
        generation,
        tuis,
        omitted: false,
    };
    if codec::encode(&full).is_ok() {
        return full;
    }
    ControlResponse::LiveTuis {
        generation,
        tuis: Vec::new(),
        omitted: true,
    }
}
