//! Controller-side entry point into the registry's shared compatibility decision.

use std::path::PathBuf;

use crate::{
    agent::{
        AgentError, AgentFrontend, Preflight,
        command_probe::{Budget, CancelToken},
        preflight::{PreflightError, binding::CheckedCommand, unavailable_error},
        registry::{Compatibility, LaunchMode, registration},
    },
    workspace::WorkspaceContext,
};

/// Evaluate the registered compatibility decision for a real frontend adapter.
///
/// Test doubles that do not expose a configured literal command return `Ok(None)`
/// so explicit in-memory controller tests do not shell out. Every real frontend
/// adapter returns `Some((Compatibility, CheckedCommand))` and is gated through
/// the exact same `FrontendRegistration::decide` path as `brain tasks doctor`.
pub(crate) fn decide_for_frontend(
    workspace: &WorkspaceContext,
    frontend: &dyn AgentFrontend,
    mode: LaunchMode,
    budget: Budget,
    cancel: &CancelToken,
) -> Result<Option<(Compatibility, CheckedCommand)>, AgentError> {
    let Some(command) = frontend.configured_command() else {
        return Ok(None);
    };
    let kind = frontend.kind();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let preflight = Preflight::for_command(
        kind,
        command,
        Some(workspace.root()),
        Some(workspace.id()),
        home.as_deref(),
        budget,
        cancel.clone(),
    )
    .map_err(|error| match error {
        PreflightError::NotFound => unavailable_error(kind),
        PreflightError::Rejected(err) => err,
    })?;
    let compatibility = registration(kind).decide(&preflight, mode)?;
    let checked = preflight.checked_command();
    Ok(Some((compatibility, checked)))
}
