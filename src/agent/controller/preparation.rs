//! Single-use launch preparation, context validation, private bundle lifecycle,
//! and scoped capability rollback owned by `AgentController`.

use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs::{self, OpenOptions},
    io::Read as _,
    os::unix::fs::OpenOptionsExt as _,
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

const MANAGED_LIFECYCLE_ASSETS: [(&str, &[u8]); 5] = [
    (
        "agent_session_start_hook.py",
        include_bytes!("../../../scripts/agent_session_start_hook.py"),
    ),
    (
        "agent_session_stop_hook.py",
        include_bytes!("../../../scripts/agent_session_stop_hook.py"),
    ),
    (
        "receiver_observation_bridge.py",
        include_bytes!("../../../scripts/receiver_observation_bridge.py"),
    ),
    (
        "opencode_brain_plugin.js",
        include_bytes!("../../../scripts/opencode_brain_plugin.js"),
    ),
    (
        "pi_brain_extension.ts",
        include_bytes!("../../../scripts/pi_brain_extension.ts"),
    ),
];

/// Validated, single-use launch state ready to hand to `AgentTransport::spawn`.
pub(crate) struct PreparedLaunch {
    pub(crate) spec: LaunchSpec,
    prepared_request: LaunchRequest,
    bundle: Option<LaunchBundle>,
    workspace: Arc<WorkspaceContext>,
    preexisting_capabilities: Option<BTreeSet<OsString>>,
    budget: crate::agent::command_probe::Budget,
    cancel: crate::agent::command_probe::CancelToken,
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
        let budget = request
            .preparation_budget()
            .unwrap_or_else(crate::agent::command_probe::Budget::default_now);
        let cancel = request.preparation_cancel().cloned().unwrap_or_default();
        ensure_preparation_active(budget, &cancel)?;

        let preexisting_capabilities = snapshot_capability_entries(request.workspace());
        let prepared = request.prepare_instructions()?;
        ensure_preparation_active(budget, &cancel)?;
        frontend.ensure_available()?;
        ensure_preparation_active(budget, &cancel)?;

        // Verify managed workspace lifecycle bytes with O_NOFOLLOW before copying
        // them into this launch's private 0700/0600 bundle. Fail closed on error.
        let lifecycle_files = match verified_lifecycle_bytes(request.workspace().root()) {
            Ok(files) => files,
            Err(error) => {
                rollback_scoped_capabilities(request.workspace(), preexisting_capabilities.as_ref());
                return Err(error);
            }
        };
        let launches_dir = controller_workspace.paths().launches_dir();
        let _ = crate::agent::controller::bundle::reap_stale_bundles(&launches_dir);
        let bundle = match LaunchBundle::create(&launches_dir, &lifecycle_files) {
            Ok(bundle) => bundle,
            Err(error) => {
                rollback_scoped_capabilities(request.workspace(), preexisting_capabilities.as_ref());
                return Err(error);
            }
        };
        let prepared = prepared
            .with_launch_bundle_paths(
                bundle.root().to_path_buf(),
                bundle.lifecycle_dir().to_path_buf(),
            )
            .with_preparation_controls(budget, cancel.clone());

        if let Err(error) = ensure_preparation_active(budget, &cancel) {
            rollback_scoped_capabilities(request.workspace(), preexisting_capabilities.as_ref());
            let _ = bundle.cleanup_before_spawn();
            return Err(error);
        }

        let mut spec = match frontend.launch_spec(&prepared) {
            Ok(spec) => spec,
            Err(error) => {
                rollback_scoped_capabilities(request.workspace(), preexisting_capabilities.as_ref());
                let _ = bundle.cleanup_before_spawn();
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

        // Expose BRAIN_LIFECYCLE_DIR only after the bundle contains all verified 0600 scripts.
        spec.environment.push((
            "BRAIN_LIFECYCLE_DIR".to_owned(),
            bundle.lifecycle_dir().display().to_string(),
        ));

        if !crate::agent::frontend::shell_command_is_transport_safe(&spec.command) {
            let error = AgentError::Frontend(
                "agent launch command exceeds the 96 KiB shell argument safety limit".to_owned(),
            );
            rollback_scoped_capabilities(request.workspace(), preexisting_capabilities.as_ref());
            let rollback = frontend.rollback_launch(&prepared);
            let _ = bundle.cleanup_before_spawn();
            return Err(match rollback {
                Ok(()) => error,
                Err(rollback_error) => AgentError::Frontend(format!(
                    "{error}; launch rollback failed: {rollback_error}"
                )),
            });
        }

        Ok(PreparedLaunch {
            spec,
            prepared_request: prepared,
            bundle: Some(bundle),
            workspace: Arc::clone(controller_workspace),
            preexisting_capabilities,
            budget,
            cancel,
        })
    }

    /// Execute the spawn barrier, updating bundle ownership before and after
    /// `transport.spawn`, and rolling back ONLY newly created artifacts on error.
    pub(crate) fn spawn(
        mut prepared: PreparedLaunch,
        frontend: &dyn AgentFrontend,
        transport: &mut dyn AgentTransport,
    ) -> Result<Option<LaunchBundle>, AgentError> {
        if let Err(error) = ensure_preparation_active(prepared.budget, &prepared.cancel) {
            rollback_scoped_capabilities(
                &prepared.workspace,
                prepared.preexisting_capabilities.as_ref(),
            );
            let _ = frontend.rollback_launch(&prepared.prepared_request);
            if let Some(bundle) = prepared.bundle.take() {
                let _ = bundle.cleanup_before_spawn();
            }
            return Err(error);
        }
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

fn ensure_preparation_active(
    budget: crate::agent::command_probe::Budget,
    cancel: &crate::agent::command_probe::CancelToken,
) -> Result<(), AgentError> {
    if cancel.is_cancelled() {
        return Err(AgentError::Frontend(
            "agent launch preparation was cancelled".to_owned(),
        ));
    }
    if std::time::Instant::now() >= budget.effective_end() {
        return Err(AgentError::Frontend(
            "agent launch preparation exceeded its deadline".to_owned(),
        ));
    }
    Ok(())
}

fn verified_lifecycle_bytes(workspace_root: &Path) -> Result<Vec<(&'static str, &'static [u8])>, AgentError> {
    for rel_dir in [".brain", ".brain/hooks"] {
        let dir_path = workspace_root.join(rel_dir);
        match fs::symlink_metadata(&dir_path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(AgentError::Frontend(format!(
                    "refusing symlinked managed lifecycle directory `{rel_dir}`"
                )));
            }
            Ok(meta) if !meta.is_dir() => {
                return Err(AgentError::Frontend(format!(
                    "managed lifecycle path `{rel_dir}` is not a directory"
                )));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(AgentError::Frontend(format!(
                    "inspect managed lifecycle directory `{rel_dir}`: {error}"
                )));
            }
        }
    }

    let hooks_dir = workspace_root.join(".brain/hooks");
    let mut verified = Vec::with_capacity(MANAGED_LIFECYCLE_ASSETS.len());
    for &(name, expected) in &MANAGED_LIFECYCLE_ASSETS {
        let path = hooks_dir.join(name);
        match OpenOptions::new()
            .read(true)
            .custom_flags(nix::fcntl::OFlag::O_NOFOLLOW.bits())
            .open(&path)
        {
            Ok(mut file) => {
                let meta = file.metadata().map_err(|error| {
                    AgentError::Frontend(format!(
                        "stat managed lifecycle script `.brain/hooks/{name}`: {error}"
                    ))
                })?;
                if !meta.is_file() {
                    return Err(AgentError::Frontend(format!(
                        "managed lifecycle script `.brain/hooks/{name}` is not a regular file"
                    )));
                }
                let mut actual = Vec::new();
                file.read_to_end(&mut actual).map_err(|error| {
                    AgentError::Frontend(format!(
                        "read managed lifecycle script `.brain/hooks/{name}`: {error}"
                    ))
                })?;
                if actual != expected {
                    let cat = crate::agent::classify_stage_failure(
                        crate::agent::LaunchFailureStage::Integrity,
                    );
                    crate::logging::log(format!(
                        "lifecycle script integrity failed category={}",
                        cat.code()
                    ));
                    return Err(AgentError::Frontend(format!(
                        "modified managed lifecycle script `.brain/hooks/{name}` does not match expected Brain bytes"
                    )));
                }
                verified.push((name, expected));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                verified.push((name, expected));
            }
            Err(error) if error.raw_os_error() == Some(nix::libc::ELOOP) => {
                return Err(AgentError::Frontend(format!(
                    "refusing symlinked managed lifecycle script `.brain/hooks/{name}`"
                )));
            }
            Err(error) => {
                return Err(AgentError::Frontend(format!(
                    "open managed lifecycle script `.brain/hooks/{name}`: {error}"
                )));
            }
        }
    }
    Ok(verified)
}

#[cfg(test)]
mod tests;
