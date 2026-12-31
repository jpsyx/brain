//! The spawn barrier and custody of potentially started process groups.

use super::{Preparation, PreparedLaunch, ensure_preparation_active};
use crate::agent::{
    AgentError, AgentFrontend, AgentTransport,
    controller::{bundle::LaunchBundle, ownership, stop::StopState},
};
use crate::ownership::lease::LaunchLease;

impl Preparation {
    /// Execute the spawn barrier, re-verifying workspace/file identities,
    /// recording bundle ownership before and after `transport.spawn`, and
    /// cleaning up ONLY this launch's own private bundle on pre-spawn error.
    pub(crate) fn spawn(
        mut prepared: PreparedLaunch,
        frontend: &dyn AgentFrontend,
        transport: &mut dyn AgentTransport,
        active_bundle: &mut Option<LaunchBundle>,
        active_lease: &mut Option<LaunchLease>,
        stop: &mut StopState,
    ) -> Result<(), AgentError> {
        if active_lease.is_some()
            || active_bundle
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
            let cat =
                crate::agent::classify_stage_failure(crate::agent::LaunchFailureStage::Integrity);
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
        if let Err(error) = transport.prepare_spawn() {
            let _ = frontend.rollback_launch(&prepared.prepared_request);
            if let Some(bundle) = prepared.bundle.take() {
                let _ = bundle.cleanup_before_spawn();
            }
            return Err(error);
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
        if let Some(lease) = prepared.lease.as_mut() {
            match lease.mark_spawning() {
                Ok(guard) => {
                    prepared.spec.guard = guard;
                    ownership::wait_at_test_spawn_gate(std::env::var_os("BRAIN_TEST_SPAWN_GATE"));
                }
                Err(error) => {
                    let _ = frontend.rollback_launch(&prepared.prepared_request);
                    if let Some(bundle) = prepared.bundle.take() {
                        let _ = bundle.cleanup_before_spawn();
                    }
                    return Err(error.into());
                }
            }
        }
        // Issue `grant.json` inside the pre-spawn immediate DB boundary (or
        // `grant.lock` for untracked skills) right after DB ownership is acquired
        // and immediately before `transport.spawn`.
        if let (Some(bundle), Some((state_db, launch_grant))) =
            (prepared.bundle.as_mut(), prepared.pending_grant.take())
            && let Err(grant_err) = bundle.write_grant(state_db.as_deref(), &launch_grant)
        {
            if let Some(lease) = prepared.lease.as_mut() {
                lease.cancel_before_spawn();
            }
            let _ = frontend.rollback_launch(&prepared.prepared_request);
            if let Some(bundle) = prepared.bundle.take() {
                let _ = bundle.cleanup_before_spawn();
            }
            return Err(grant_err);
        }
        // This last cancellation read is the transport-entry boundary. Once
        // crossed, cancellation revokes adoption and requires a checked stop.
        let entry = prepared
            .lease
            .as_ref()
            .map_or(Ok(()), |lease| {
                lease.recheck_before_spawn().map_err(AgentError::from)
            })
            .and_then(|()| ensure_preparation_active(prepared.budget, &prepared.cancel));
        if let Err(error) = entry {
            if let Some(lease) = prepared.lease.as_mut() {
                lease.cancel_before_spawn();
            }
            let _ = frontend.rollback_launch(&prepared.prepared_request);
            if let Some(bundle) = prepared.bundle.take() {
                let _ = bundle.revoke_grant();
                let _ = bundle.cleanup_before_spawn();
            }
            return Err(error);
        }
        // The transport can unwind after starting a group. Transfer custody
        // before entry so PreparedLaunch::drop cannot erase a live bundle.
        *active_lease = prepared.lease.take();
        *active_bundle = prepared.bundle.take();
        *stop = StopState::Running;
        if let Err(spawn_error) = transport.spawn(&prepared.spec) {
            if active_lease.is_none() {
                // Unowned callers decide whether failed launches need durable
                // cleanup. An inner shutdown would consume their first attempt.
                let rollback = frontend.rollback_launch(&prepared.prepared_request);
                if let Some(bundle) = active_bundle.take() {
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
            if let Some(lease) = active_lease.as_mut() {
                lease.mark_failed();
            }
            ownership::keep_running(active_lease.as_ref(), transport.child_pid());
            if let Some(bundle) = active_bundle.as_mut() {
                let _ = bundle.revoke_grant();
                let _ = bundle.mark_spawned(transport.child_pid());
                bundle.mark_cleanup_pending();
            }
            // A transport error can follow a partial spawn. Only shutdown proves
            // the whole group is gone, even when no leader is observable.
            if let Err(shutdown_error) = transport.shutdown() {
                return Err(AgentError::Transport(format!(
                    "{spawn_error}; child shutdown failed: {shutdown_error}; retry cleanup before reusing this session"
                )));
            }
            let rollback = frontend.rollback_launch(&prepared.prepared_request);
            if let Some(bundle) = active_bundle.take()
                && let Err(boxed) = bundle.confirm_exit_and_cleanup()
            {
                let (mut retained, _) = *boxed;
                retained.mark_cleanup_pending();
                *active_bundle = Some(retained);
            }
            if active_bundle.is_none() {
                ownership::give_back(active_lease);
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
            if let Some(lease) = active_lease.as_mut() {
                lease.mark_failed();
            }
            if transport.shutdown().is_ok() {
                ownership::give_back(active_lease);
                let _ = frontend.rollback_launch(&prepared.prepared_request);
                if let Some(bundle) = active_bundle.take()
                    && let Err(boxed) = bundle.confirm_exit_and_cleanup()
                {
                    let (mut retained, _cleanup_err) = *boxed;
                    retained.mark_cleanup_pending();
                    *active_bundle = Some(retained);
                }
                return Err(recheck_err);
            }
            if let Some(bundle) = active_bundle.as_mut() {
                // Revoke grant.json immediately so the rogue child cannot publish,
                // while retaining the bundle AND its exclusive kernel lock on
                // `AgentController` until `shutdown()` confirms child exit.
                let _ = bundle.revoke_grant();
                let _ = bundle.mark_spawned(transport.child_pid());
                bundle.mark_cleanup_pending();
            }
            ownership::keep_running(active_lease.as_ref(), transport.child_pid());
            return Err(AgentError::Frontend(
                "configured agent executable changed after spawn and child shutdown failed; child may still be running; retry cleanup before reusing this session"
                    .to_owned(),
            ));
        }
        if let Some(bundle) = active_bundle.as_mut()
            && let Err(mark_err) = bundle.mark_spawned(transport.child_pid())
        {
            // Keep the live bundle and its exclusive kernel lock so an uncertain
            // owner can never be reaped while the child may still be running.
            crate::logging::log(format!(
                "launch bundle mark_spawned failed (retaining owner lock): {mark_err}"
            ));
        }
        ownership::keep_running(active_lease.as_ref(), transport.child_pid());
        Ok(())
    }
}
