//! Single-use launch preparation, context validation, descriptor-confined
//! lifecycle verification, and private bundle ownership owned by `AgentController`.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    actor::ActorContext,
    agent::{
        AgentError, AgentFrontend, AgentTransport, LaunchRequest, LaunchSpec,
        controller::bundle::LaunchBundle,
        preflight::files::{VerifiedInputs, verify_workspace_files},
    },
    workspace::WorkspaceContext,
};

const RESERVED_LAUNCH_ENV: [&str; 4] = [
    "BRAIN_LIFECYCLE_DIR",
    "BRAIN_LAUNCH_NONCE",
    "BRAIN_OPENCODE_RESUME_ID",
    "BRAIN_REQUIRE_GRANT",
];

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
///
/// Owns ONLY its own UUID-scoped `LaunchBundle` (never sweeping shared
/// capability directories that concurrent launches may own). Dropping an
/// unspawned `PreparedLaunch` cleans up its private bundle safely.
pub(crate) struct PreparedLaunch {
    pub(crate) spec: LaunchSpec,
    prepared_request: LaunchRequest,
    bundle: Option<LaunchBundle>,
    pending_grant: Option<(Option<PathBuf>, super::bundle::grant::LaunchGrant)>,
    verified_inputs: Option<VerifiedInputs>,
    checked_command: Option<crate::agent::preflight::binding::CheckedCommand>,
    budget: crate::agent::command_probe::Budget,
    cancel: crate::agent::command_probe::CancelToken,
}

/// Drives the unified launch preparation and spawn barrier for `AgentController`.
pub(crate) struct Preparation;

impl Preparation {
    /// Validate context, prepare instructions and capabilities, verify managed
    /// lifecycle scripts through descriptor-confined `O_NONBLOCK`/`O_NOFOLLOW`
    /// checks, strip reserved ambient env, and verify the 96 KiB transport budget.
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

        let mode = crate::agent::registry::LaunchMode::for_launch(
            request.session_plan(),
            request.initial_prompt(),
        );
        let decision = crate::agent::controller::compatibility::decide_for_frontend(
            controller_workspace,
            frontend,
            mode,
            budget,
            &cancel,
        )?;
        ensure_preparation_active(budget, &cancel)?;
        let (compatibility, checked_command) = if let Some((compat, checked)) = decision {
            (Some(compat), Some(checked))
        } else {
            frontend.ensure_available_with(budget, &cancel)?;
            (None, None)
        };
        ensure_preparation_active(budget, &cancel)?;
        if let Some(checked) = checked_command.as_ref() {
            checked.recheck_fast(budget.effective_end(), &cancel)?;
        }
        let mut prepared = request.prepare_instructions()?;
        if let Some(compat) = compatibility {
            prepared = prepared.with_compatibility(compat);
        }
        if let Some(checked) = checked_command.as_ref() {
            prepared = prepared.with_checked_command(checked.clone());
        }
        ensure_preparation_active(budget, &cancel)?;

        // Verify managed workspace lifecycle bytes via descriptor-confined
        // openat + O_NOFOLLOW + O_NONBLOCK + bounded read before copying into
        // this launch's private 0700/0600 bundle. Fail closed on error.
        let (lifecycle_files, verified_inputs) =
            verify_managed_lifecycle_inputs(request.workspace())?;

        let launches_dir = controller_workspace.paths().launches_dir();
        let _ = crate::agent::controller::bundle::reap_stale_bundles(&launches_dir);
        let bundle = LaunchBundle::create(&launches_dir, &lifecycle_files)?;
        let prepared = prepared
            .with_launch_bundle_paths(
                bundle.root().to_path_buf(),
                bundle.lifecycle_dir().to_path_buf(),
            )
            .with_preparation_controls(budget, cancel.clone());

        if let Err(error) = ensure_preparation_active(budget, &cancel) {
            let _ = bundle.cleanup_before_spawn();
            return Err(error);
        }

        if let Some(checked) = checked_command.as_ref()
            && let Err(error) = checked.recheck_fast(budget.effective_end(), &cancel)
        {
            let _ = bundle.cleanup_before_spawn();
            return Err(error);
        }
        let mut spec = match frontend.launch_spec(&prepared) {
            Ok(spec) => spec,
            Err(error) => {
                let _ = bundle.cleanup_before_spawn();
                return Err(error);
            }
        };

        if let Some(checked) = checked_command.as_ref() {
            checked.bind_launch_spec(&mut spec);
        }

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

        // Construct the per-launch grant payload bound to this launch's nonce
        // and generation; `grant.json` is written only at `Preparation::spawn`
        // inside the pre-spawn immediate DB boundary right before spawn.
        let instance_id = spec
            .environment
            .iter()
            .rev()
            .find(|(k, _)| k == "BRAIN_INSTANCE_ID")
            .map(|(_, v)| v.clone());
        let pid = spec
            .environment
            .iter()
            .rev()
            .find(|(k, _)| k == "BRAIN_PID")
            .and_then(|(_, v)| v.parse::<u32>().ok());
        let response_id = spec
            .environment
            .iter()
            .rev()
            .find(|(k, _)| k == "BRAIN_RESPONSE_ID")
            .map(|(_, v)| v.clone());
        let state_db = spec
            .environment
            .iter()
            .rev()
            .find(|(k, _)| k == "BRAIN_STATE_DB")
            .map(|(_, v)| PathBuf::from(v));
        let role = if prepared.actor().channel().as_str() != "interactive" {
            "receiver"
        } else if instance_id.is_none() {
            "skill"
        } else {
            "manual"
        };
        let expected_native_id = match prepared.session_plan() {
            crate::agent::SessionPlan::Resume(session) => Some(session.as_str().to_owned()),
            crate::agent::SessionPlan::Fresh(session) => {
                if role == "receiver" {
                    instance_id
                        .as_deref()
                        .map(|id| format!("pending-receiver-{id}"))
                        .or_else(|| Some(session.as_str().to_owned()))
                } else {
                    Some(session.as_str().to_owned())
                }
            }
        };
        let generation = prepared
            .launch_generation()
            .unwrap_or_else(super::bundle::grant::next_generation);
        let launch_grant = super::bundle::grant::LaunchGrant::new(
            super::bundle::grant::LaunchGrantIdentity {
                launch_nonce: bundle.launch_nonce().to_owned(),
                generation,
                role: role.to_owned(),
                workspace_id: prepared.workspace().id().to_string(),
                actor_id: prepared.actor().user_id().as_str().to_owned(),
                channel: prepared.actor().channel().as_str().to_owned(),
                frontend: frontend.kind().as_str().to_owned(),
                owner_lock_id: bundle.owner_lock_id().to_owned(),
            },
        )
        .with_instance_id(instance_id)
        .with_pid(pid)
        .with_expected_native_id(expected_native_id)
        .with_response_id(response_id);

        // Expose controller-owned BRAIN_LIFECYCLE_DIR + BRAIN_LAUNCH_NONCE;
        // `grant.json` itself is written only at `Preparation::spawn` inside
        // the pre-spawn immediate DB boundary after ownership is acquired.
        spec.environment.push((
            "BRAIN_LIFECYCLE_DIR".to_owned(),
            bundle.lifecycle_dir().display().to_string(),
        ));
        spec.environment.push((
            "BRAIN_LAUNCH_NONCE".to_owned(),
            bundle.launch_nonce().to_owned(),
        ));

        if !crate::agent::frontend::shell_command_is_transport_safe(&spec.command) {
            let error = AgentError::Frontend(
                "agent launch command exceeds the 96 KiB shell argument safety limit".to_owned(),
            );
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
            pending_grant: Some((state_db, launch_grant)),
            verified_inputs,
            checked_command,
            budget,
            cancel,
        })
    }

    /// Execute the spawn barrier, re-verifying workspace/file identities,
    /// recording bundle ownership before and after `transport.spawn`, and
    /// cleaning up ONLY this launch's own private bundle on pre-spawn error.
    pub(crate) fn spawn(
        mut prepared: PreparedLaunch,
        frontend: &dyn AgentFrontend,
        transport: &mut dyn AgentTransport,
        active_bundle: &mut Option<LaunchBundle>,
    ) -> Result<(), AgentError> {
        if active_bundle
            .as_ref()
            .is_some_and(LaunchBundle::is_cleanup_pending)
        {
            let _ = frontend.rollback_launch(&prepared.prepared_request);
            if let Some(bundle) = prepared.bundle.take() {
                let _ = bundle.cleanup_before_spawn();
            }
            return Err(AgentError::Frontend(
                "previous child cleanup is still pending; shut down the active child before spawning again"
                    .to_owned(),
            ));
        }
        if let Err(error) = ensure_preparation_active(prepared.budget, &prepared.cancel) {
            let _ = frontend.rollback_launch(&prepared.prepared_request);
            if let Some(bundle) = prepared.bundle.take() {
                let _ = bundle.cleanup_before_spawn();
            }
            return Err(error);
        }
        if let Some(checked) = prepared.checked_command.as_ref()
            && let Err(recheck_err) =
                checked.recheck_fast(prepared.budget.effective_end(), &prepared.cancel)
        {
            let _ = frontend.rollback_launch(&prepared.prepared_request);
            if let Some(bundle) = prepared.bundle.take() {
                let _ = bundle.cleanup_before_spawn();
            }
            return Err(recheck_err);
        }
        if let Some(inputs) = prepared.verified_inputs.as_ref()
            && let Err(verify_err) = inputs.recheck()
        {
            let cat = crate::agent::classify_stage_failure(
                crate::agent::LaunchFailureStage::Integrity,
            );
            crate::logging::log(format!(
                "pre-spawn workspace input recheck failed category={} detail={verify_err:?}",
                cat.code()
            ));
            let _ = frontend.rollback_launch(&prepared.prepared_request);
            if let Some(bundle) = prepared.bundle.take() {
                let _ = bundle.cleanup_before_spawn();
            }
            return Err(AgentError::Frontend(format!(
                "managed lifecycle inputs changed before spawn: {verify_err:?}"
            )));
        }
        if let Some(bundle) = prepared.bundle.as_mut()
            && let Err(mark_err) = bundle.mark_spawning()
        {
            let _ = frontend.rollback_launch(&prepared.prepared_request);
            if let Some(bundle) = prepared.bundle.take() {
                let _ = bundle.cleanup_before_spawn();
            }
            return Err(mark_err);
        }
        // Issue `grant.json` inside the pre-spawn immediate DB boundary (or
        // `grant.lock` for untracked skills) right after DB ownership is acquired
        // and immediately before `transport.spawn`.
        if let (Some(bundle), Some((state_db, launch_grant))) =
            (prepared.bundle.as_mut(), prepared.pending_grant.take())
            && let Err(grant_err) = bundle.write_grant(state_db.as_deref(), &launch_grant)
        {
            let _ = frontend.rollback_launch(&prepared.prepared_request);
            if let Some(bundle) = prepared.bundle.take() {
                let _ = bundle.cleanup_before_spawn();
            }
            return Err(grant_err);
        }
        if let Err(spawn_error) = transport.spawn(&prepared.spec) {
            let rollback = frontend.rollback_launch(&prepared.prepared_request);
            if let Some(bundle) = prepared.bundle.take() {
                let _ = bundle.revoke_grant();
                let _ = bundle.cleanup_before_spawn();
            }
            return Err(match rollback {
                Ok(()) => spawn_error,
                Err(rollback_error) => AgentError::Frontend(format!(
                    "{spawn_error}; launch rollback failed: {rollback_error}"
                )),
            });
        }
        if let Some(checked) = prepared.checked_command.as_ref()
            && let Err(recheck_err) =
                checked.recheck_fast(prepared.budget.effective_end(), &prepared.cancel)
        {
            if transport.shutdown().is_ok() {
                let _ = frontend.rollback_launch(&prepared.prepared_request);
                if let Some(bundle) = prepared.bundle.take()
                    && let Err(boxed) = bundle.confirm_exit_and_cleanup()
                {
                    let (mut retained, _cleanup_err) = *boxed;
                    retained.mark_cleanup_pending();
                    *active_bundle = Some(retained);
                }
                return Err(recheck_err);
            }
            if let Some(mut bundle) = prepared.bundle.take() {
                // Revoke grant.json immediately so the rogue child cannot publish,
                // while retaining the bundle AND its exclusive kernel lock on
                // `AgentController` until `shutdown()` confirms child exit.
                let _ = bundle.revoke_grant();
                let _ = bundle.mark_spawned(transport.child_pid());
                bundle.mark_cleanup_pending();
                *active_bundle = Some(bundle);
            }
            return Err(AgentError::Frontend(
                "configured agent executable changed after spawn and child shutdown failed; child may still be running; retry cleanup before reusing this session"
                    .to_owned(),
            ));
        }
        if let Some(bundle) = prepared.bundle.as_mut()
            && let Err(mark_err) = bundle.mark_spawned(transport.child_pid())
        {
            // Keep the live bundle and its exclusive kernel lock so an uncertain
            // owner can never be reaped while the child may still be running.
            crate::logging::log(format!(
                "launch bundle mark_spawned failed (retaining owner lock): {mark_err}"
            ));
        }
        *active_bundle = prepared.bundle.take();
        Ok(())
    }
}

impl Drop for PreparedLaunch {
    fn drop(&mut self) {
        if let Some(bundle) = self.bundle.take() {
            let _ = bundle.cleanup_before_spawn();
        }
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

/// Verify any present managed lifecycle scripts under `.brain/hooks/` using the
/// descriptor-confined `O_NOFOLLOW | O_NONBLOCK` bounded verifier (and workspace
/// manifest UUID when `.config/workspace.json` is present), returning the
/// canonical embedded bytes for the private launch bundle plus the `VerifiedInputs`
/// snapshot for pre-spawn recheck.
type VerifiedLifecycleBundle = (Vec<(&'static str, &'static [u8])>, Option<VerifiedInputs>);

fn verify_managed_lifecycle_inputs(
    workspace: &WorkspaceContext,
) -> Result<VerifiedLifecycleBundle, AgentError> {
    let root = workspace.root();
    for rel_dir in [".brain", ".brain/hooks"] {
        let dir_path = root.join(rel_dir);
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

    let mut present_rel_paths: Vec<(PathBuf, &'static [u8])> = Vec::new();
    let mut verified_files = Vec::with_capacity(MANAGED_LIFECYCLE_ASSETS.len());
    for &(name, expected) in &MANAGED_LIFECYCLE_ASSETS {
        let rel = PathBuf::from(".brain/hooks").join(name);
        let full = root.join(&rel);
        // Use symlink_metadata (nonblocking, never opens FIFOs or follows symlinks)
        // to decide whether a workspace copy exists; if it exists (including a
        // FIFO or symlink), pass it to `verify_workspace_files` which opens via
        // descriptor-confined `openat(O_NOFOLLOW | O_NONBLOCK)` and fails closed.
        match fs::symlink_metadata(&full) {
            Ok(_) => present_rel_paths.push((rel, expected)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(AgentError::Frontend(format!(
                    "inspect managed lifecycle script `.brain/hooks/{name}`: {error}"
                )));
            }
        }
        verified_files.push((name, expected));
    }

    let expected_workspace_id = root
        .join(".config/workspace.json")
        .exists()
        .then_some(workspace.id());
    let verified_inputs = if !present_rel_paths.is_empty() || expected_workspace_id.is_some() {
        let specs: Vec<(&Path, &[u8])> = present_rel_paths
            .iter()
            .map(|(path, bytes)| (path.as_path(), *bytes))
            .collect();
        match verify_workspace_files(root, expected_workspace_id, &specs) {
            Ok(inputs) => Some(inputs),
            Err(error) => {
                let cat = crate::agent::classify_stage_failure(
                    crate::agent::LaunchFailureStage::Integrity,
                );
                crate::logging::log(format!(
                    "managed lifecycle verification failed category={} detail={error:?}",
                    cat.code()
                ));
                return Err(AgentError::Frontend(format!(
                    "modified managed lifecycle script verification failed: {error:?}"
                )));
            }
        }
    } else {
        None
    };

    Ok((verified_files, verified_inputs))
}

#[cfg(test)]
mod binding_tests;
#[cfg(test)]
mod tests;
