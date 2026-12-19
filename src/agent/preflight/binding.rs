//! Immutable checked-command snapshot bound across discovery, trust, and spawn.

use std::{ffi::OsStr, path::PathBuf, time::Instant};

use crate::agent::{
    AgentError, AgentKind,
    command_probe::CancelToken,
    direct_command::{ResolveError, parse_launch, resolve_executable},
    preflight::FileIdentity,
};

/// Verified executable identity and forwarding chain captured during preflight.
///
/// Re-checked immediately before `AgentTransport::spawn` so symlink swaps,
/// same-size content replacements, or wrapper/runtime drift after preparation
/// fail closed before any child starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckedCommand {
    kind: AgentKind,
    raw_command: String,
    path_env: String,
    resolved_executable: PathBuf,
    executable_identity: FileIdentity,
    forwarder_chain: Vec<(PathBuf, FileIdentity)>,
}

impl CheckedCommand {
    pub(super) const fn new(
        kind: AgentKind,
        raw_command: String,
        path_env: String,
        resolved_executable: PathBuf,
        executable_identity: FileIdentity,
        forwarder_chain: Vec<(PathBuf, FileIdentity)>,
    ) -> Self {
        Self {
            kind,
            raw_command,
            path_env,
            resolved_executable,
            executable_identity,
            forwarder_chain,
        }
    }

    /// Re-resolve and compare the executable and entire forwarding chain before spawn.
    pub(crate) fn recheck(
        &self,
        deadline: Instant,
        cancel: &CancelToken,
    ) -> Result<(), AgentError> {
        let parsed = parse_launch(self.kind, &self.raw_command)?;
        let resolved = resolve_executable(
            self.kind,
            &parsed,
            Some(OsStr::new(&self.path_env)),
            deadline,
            cancel,
        )
        .map_err(|error| match error {
            ResolveError::NotFound => AgentError::Frontend(
                "configured agent executable disappeared or changed before spawn; retry to verify the current binary"
                    .to_owned(),
            ),
            ResolveError::Rejected(err) => err,
        })?;
        if resolved.resolved_executable != self.resolved_executable
            || resolved.executable_identity != self.executable_identity
            || resolved.forwarder_chain != self.forwarder_chain
        {
            return Err(AgentError::Frontend(
                "configured agent executable changed before spawn; retry to verify the current binary"
                    .to_owned(),
            ));
        }
        Ok(())
    }
}
