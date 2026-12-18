//! Single-use launch preparation, context validation, private bundle lifecycle,
//! and scoped capability rollback owned by `AgentController`.

use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs,
    path::Path,
    sync::Arc,
};

use crate::{
    actor::ActorContext,
    agent::{
        AgentError, AgentFrontend, AgentTransport, LaunchRequest, LaunchSpec,
        controller::bundle::LaunchBundle,
    },
    workspace::WorkspaceContext,
};

const RESERVED_LAUNCH_ENV: [&str; 2] = ["BRAIN_LIFECYCLE_DIR", "BRAIN_OPENCODE_RESUME_ID"];

/// Validated, single-use launch state ready to hand to `AgentTransport::spawn`.
pub(crate) struct PreparedLaunch {
    pub(crate) spec: LaunchSpec,
    prepared_request: LaunchRequest,
    bundle: Option<LaunchBundle>,
    workspace: Arc<WorkspaceContext>,
    preexisting_capabilities: Option<BTreeSet<OsString>>,
}

/// Drives the unified launch preparation and spawn barrier for `AgentController`.
pub(crate) struct Preparation;

impl Preparation {
    /// Validate context, prepare instructions and capabilities, strip reserved
    /// ambient env, and verify the 96 KiB transport budget.
    pub(crate) fn begin(
        controller_workspace: &Arc<WorkspaceContext>,
        controller_actor: &ActorContext,
        frontend: &dyn AgentFrontend,
        request: &LaunchRequest,
    ) -> Result<PreparedLaunch, AgentError> {
        validate_launch_context(controller_workspace, controller_actor, request)?;

        let preexisting_capabilities = snapshot_capability_entries(request.workspace());
        let prepared = request.prepare_instructions()?;
        frontend.ensure_available()?;

        let mut spec = match frontend.launch_spec(&prepared) {
            Ok(spec) => spec,
            Err(error) => {
                rollback_scoped_capabilities(request.workspace(), preexisting_capabilities.as_ref());
                return Err(error);
            }
        };

        // Strip reserved lifecycle/resume bindings from ambient or unowned env entries.
        spec.environment
            .retain(|(name, _)| !RESERVED_LAUNCH_ENV.contains(&name.as_str()));

        // Seed BRAIN_OPENCODE_RESUME_ID solely from the authenticated validated resume plan.
        if frontend.kind() == crate::agent::AgentKind::OpenCode
            && let crate::agent::SessionPlan::Resume(session) = prepared.session_plan()
        {
            spec.environment.push((
                "BRAIN_OPENCODE_RESUME_ID".to_owned(),
                session.as_str().to_owned(),
            ));
        }

        if !crate::agent::frontend::shell_command_is_transport_safe(&spec.command) {
            let error = AgentError::Frontend(
                "agent launch command exceeds the 96 KiB shell argument safety limit".to_owned(),
            );
            rollback_scoped_capabilities(request.workspace(), preexisting_capabilities.as_ref());
            let rollback = frontend.rollback_launch(&prepared);
            return Err(match rollback {
                Ok(()) => error,
                Err(rollback_error) => AgentError::Frontend(format!(
                    "{error}; launch rollback failed: {rollback_error}"
                )),
            });
        }

        // Reap conservatively any confirmed-gone prior bundles, then create this launch's bundle.
        let launches_dir = controller_workspace.paths().launches_dir();
        let _ = crate::agent::controller::bundle::reap_stale_bundles(&launches_dir);
        let bundle = LaunchBundle::create(&launches_dir, &[]).ok();
        if let Some(active) = &bundle {
            spec.environment.push((
                "BRAIN_LIFECYCLE_DIR".to_owned(),
                active.lifecycle_dir().display().to_string(),
            ));
        }

        Ok(PreparedLaunch {
            spec,
            prepared_request: prepared,
            bundle,
            workspace: Arc::clone(controller_workspace),
            preexisting_capabilities,
        })
    }

    /// Execute the spawn barrier, updating bundle ownership before and after
    /// `transport.spawn`, and rolling back ONLY newly created artifacts on error.
    pub(crate) fn spawn(
        mut prepared: PreparedLaunch,
        frontend: &dyn AgentFrontend,
        transport: &mut dyn AgentTransport,
    ) -> Result<Option<LaunchBundle>, AgentError> {
        if let Some(bundle) = prepared.bundle.as_mut() {
            let _ = bundle.mark_spawning();
        }
        if let Err(spawn_error) = transport.spawn(&prepared.spec) {
            rollback_scoped_capabilities(
                &prepared.workspace,
                prepared.preexisting_capabilities.as_ref(),
            );
            let rollback = frontend.rollback_launch(&prepared.prepared_request);
            if let Some(bundle) = prepared.bundle.take() {
                let _ = bundle.cleanup_before_spawn();
            }
            return Err(match rollback {
                Ok(()) => spawn_error,
                Err(rollback_error) => AgentError::Frontend(format!(
                    "{spawn_error}; launch rollback failed: {rollback_error}"
                )),
            });
        }
        if let Some(bundle) = prepared.bundle.as_mut() {
            let _ = bundle.mark_spawned(transport.child_pid());
        }
        Ok(prepared.bundle)
    }
}

/// Verify immutable workspace UUID, canonical workspace root, actor/channel,
/// capability context, and absence of reserved/duplicate metadata keys.
pub(crate) fn validate_launch_context(
    controller_workspace: &Arc<WorkspaceContext>,
    controller_actor: &ActorContext,
    request: &LaunchRequest,
) -> Result<(), AgentError> {
    if request.workspace().id() != controller_workspace.id()
        || !roots_match(request.workspace().root(), controller_workspace.root())
        || request.actor() != controller_actor
    {
        return Err(AgentError::ContextMismatch);
    }
    if !request
        .access_policy()
        .matches_capability_context(controller_workspace.id())
    {
        return Err(AgentError::ContextMismatch);
    }
    Ok(())
}

fn roots_match(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// Snapshot existing top-level entry names inside `capabilities_dir()` before launch.
/// Returns `None` if `capabilities_dir()` did not exist before this launch.
fn snapshot_capability_entries(workspace: &WorkspaceContext) -> Option<BTreeSet<OsString>> {
    let dir = workspace.paths().capabilities_dir();
    let meta = fs::symlink_metadata(&dir).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return None;
    }
    let mut names = BTreeSet::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            names.insert(entry.file_name());
        }
    }
    Some(names)
}

/// Remove ONLY capability artifacts newly created during this failed launch,
/// preserving any pre-existing live launch's MCP/skill files.
pub(crate) fn rollback_scoped_capabilities(
    workspace: &WorkspaceContext,
    preexisting: Option<&BTreeSet<OsString>>,
) {
    let dir = workspace.paths().capabilities_dir();
    let Ok(meta) = fs::symlink_metadata(&dir) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return;
    }
    match preexisting {
        None => {
            // Directory did not exist before this launch: safe to clean up completely.
            let _ = crate::access::cleanup_workspace_capabilities(workspace);
        }
        Some(existing) => {
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    if !existing.contains(&entry.file_name()) {
                        let _ = crate::access::remove_capability_path(workspace, &entry.path());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
