//! Wire types exchanged between interactive brain clients and the shared server.

use std::path::PathBuf;

use crate::ownership::model::TuiId;
use crate::server::lifecycle::LiveTui;
use serde::{Deserialize, Serialize};

use crate::server::lifecycle::{IngressId, LeaseId, ServerGeneration};
use crate::workspace::WorkspaceId;

/// The validated identity and delivery endpoint of one live TUI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeaseRegistration {
    /// This run of the TUI, as the ownership record lists it. `None` for the
    /// browser-only habits lease.
    pub tui_id: Option<TuiId>,

    /// Shared-server generation this registration targets.
    pub generation: ServerGeneration,
    /// Fresh identity for this TUI lifetime.
    pub lease_id: LeaseId,
    /// Stable workspace identity from the selected registry entry.
    pub workspace_id: WorkspaceId,
    /// Canonical registry name, never an alias.
    pub canonical_name: String,
    /// Stable external ingress identity from the workspace manifest.
    pub ingress_id: IngressId,
    /// Operating-system identity of the live TUI.
    pub tui_pid: u32,
    /// TUI-resolved root used only to compare with current machine state.
    pub resolved_root: PathBuf,
}

/// Current machine-local shared-server control protocol.
pub const CONTROL_PROTOCOL_VERSION: u16 = 4;

/// Wire-level framing for local control requests (D51).
///
/// Read-only `Snapshot` remains decodable across protocol versions so `brain
/// server status` and compatibility checks can inspect `protocol_version`.
/// Every mutating or session-scoped request requires the exact `Versioned`
/// envelope matching `CONTROL_PROTOCOL_VERSION`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum ControlWireRequest {
    Versioned {
        protocol_version: u16,
        request: ControlRequest,
    },
    SnapshotOnly(SnapshotWireRequest),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "kebab-case", deny_unknown_fields)]
pub(super) enum SnapshotWireRequest {
    Snapshot,
}

/// One newline-delimited control request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ControlRequest {
    /// Keep a lease, but accept no more messages for its workspace.
    StopIngress {
        /// Target process generation.
        generation: ServerGeneration,
        /// Lease that stops accepting.
        lease_id: LeaseId,
    },
    /// List the registered TUIs.
    LiveTuis {
        /// Target process generation.
        generation: ServerGeneration,
    },

    /// Keep the shared server alive for a browser-only habits session.
    BackgroundStart(LeaseRegistration),
    /// Register a newly ready TUI.
    Register(LeaseRegistration),
    /// Renew one live lease.
    Heartbeat {
        /// Target process generation.
        generation: ServerGeneration,
        /// Lease to renew.
        lease_id: LeaseId,
    },
    /// Reload persistent receiver intent for one exact workspace.
    RefreshEnabled {
        /// Target process generation.
        generation: ServerGeneration,
        /// Stable workspace whose live lease should be refreshed.
        workspace_id: WorkspaceId,
    },
    /// Remove one live lease before its TUI tears down.
    Unregister {
        /// Target process generation.
        generation: ServerGeneration,
        /// Lease to remove.
        lease_id: LeaseId,
    },
    /// Resolve the accepted ingress of one live workspace registration.
    WorkspaceIngress {
        /// Target process generation.
        generation: ServerGeneration,
        /// Exact workspace whose accepted ingress is requested.
        workspace_id: WorkspaceId,
    },
    /// Inspect receiver enablement on one exact live workspace lease.
    WorkspaceStatus {
        /// Target process generation.
        generation: ServerGeneration,
        /// Exact workspace whose live lease is requested.
        workspace_id: WorkspaceId,
    },
    /// Return non-sensitive process and lease status.
    Snapshot,
}

impl ControlRequest {
    /// The name of this request in the log.
    pub(super) const fn op(&self) -> &'static str {
        match self {
            Self::StopIngress { .. } => "stop-ingress",
            Self::LiveTuis { .. } => "live-tuis",
            Self::BackgroundStart(_) => "background-start",
            Self::Register(_) => "register",
            Self::Heartbeat { .. } => "heartbeat",
            Self::RefreshEnabled { .. } => "refresh-enabled",
            Self::Unregister { .. } => "unregister",
            Self::WorkspaceIngress { .. } => "workspace-ingress",
            Self::WorkspaceStatus { .. } => "workspace-status",
            Self::Snapshot => "snapshot",
        }
    }

    pub(super) const fn generation(&self) -> Option<ServerGeneration> {
        match self {
            Self::Register(registration) | Self::BackgroundStart(registration) => {
                Some(registration.generation)
            }
            Self::StopIngress { generation, .. }
            | Self::LiveTuis { generation }
            | Self::Heartbeat { generation, .. }
            | Self::RefreshEnabled { generation, .. }
            | Self::Unregister { generation, .. }
            | Self::WorkspaceIngress { generation, .. }
            | Self::WorkspaceStatus { generation, .. } => Some(*generation),
            Self::Snapshot => None,
        }
    }
}

/// Non-sensitive shared-server status returned to local clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerSnapshot {
    /// Exact control protocol understood by this server generation.
    pub protocol_version: u16,
    /// Current process generation.
    pub generation: ServerGeneration,
    /// Number of unexpired live TUI leases.
    pub live_leases: usize,
    /// Number of unexpired background (e.g. `brain habits`) leases.
    #[serde(default)]
    pub background_leases: usize,
}

/// One newline-delimited control response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ControlResponse {
    /// Every registered TUI, in workspace-name order.
    LiveTuis {
        /// Current process generation.
        generation: ServerGeneration,
        /// Empty when `omitted`.
        tuis: Vec<LiveTui>,
        /// The list did not fit in one frame.
        omitted: bool,
    },

    /// The mutation was accepted.
    Accepted {
        /// Current process generation.
        generation: ServerGeneration,
        /// Whether the final unregister requests process shutdown.
        shutdown: bool,
    },
    /// Current non-sensitive server status.
    Snapshot(ServerSnapshot),
    /// The accepted ingress of an exact live workspace registration.
    WorkspaceIngress {
        /// Current process generation.
        generation: ServerGeneration,
        /// `None` when that workspace has no live lease in this generation.
        ingress_id: Option<IngressId>,
        /// Ephemeral local capability owned by that exact live lease.
        lease_id: Option<LeaseId>,
    },
    /// Whether an exact live workspace lease gets new messages.
    WorkspaceStatus {
        /// Current process generation.
        generation: ServerGeneration,
        /// Number of unexpired leases in this generation.
        live_leases: usize,
        /// False when its receiver is off, and once its TUI is quitting. `None`
        /// when that workspace has no live lease in this generation.
        receiver_enabled: Option<bool>,
    },
    /// The request targeted a previous process generation.
    StaleGeneration,
    /// The request was syntactically valid but could not be accepted.
    Rejected {
        /// Human-readable local diagnostic.
        message: String,
    },
}
