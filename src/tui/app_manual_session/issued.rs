//! One exact workspace registration per issued manual spawn. A worker owns the
//! controller until the UI can adopt it or transfer it to checked cleanup.

mod ready;

pub(in crate::tui) use ready::ReadyManualSpawn;

use super::ManualLaunchTarget;
use crate::agent::{IssuedSpawn, SessionStore};
use crate::manual_session::ManualSessionRecord;
use crate::tui::App;
use crate::tui::model::{BrainTab, SessionHandle};
use crate::tui::state::{
    AdmissionKind, AdmissionPhase, DeferredManualCleanup, ManualCleanupKind, PendingLaunchTarget,
};
use anyhow::{Context as _, Result};

pub(in crate::tui) struct ManualSpawn {
    pub(in crate::tui) target: PendingLaunchTarget,
    pub(in crate::tui) generation: u64,
    spawn: IssuedSpawn,
    handoff: ManualHandoff,
}

impl ManualSpawn {
    pub(in crate::tui) fn cancel(&self) {
        self.spawn.cancel();
    }

    pub(in crate::tui) fn is_finished(&self) -> bool {
        self.spawn.is_finished()
    }

    pub(in crate::tui) const fn handle(&self) -> SessionHandle {
        self.handoff.cleanup.handle
    }

    pub(in crate::tui) fn rename(&mut self, record: &ManualSessionRecord) {
        self.handoff.cleanup.record.name.clone_from(&record.name);
    }
}

struct ManualHandoff {
    target: ManualLaunchTarget,
    cleanup: DeferredManualCleanup,
    response_id: String,
    resumed_session_id: Option<String>,
    prompt_started_turn: bool,
    select_on_ready: bool,
}

impl App {
    pub(super) fn issue_manual_spawn(
        &mut self,
        settled: crate::tui::state::SettledManualLaunch,
        pending_target: PendingLaunchTarget,
        generation: u64,
    ) -> Result<()> {
        let crate::tui::state::SettledManualLaunch {
            target,
            request,
            handle,
            controller,
            prepared,
            response_id,
            resumed_session_id,
            skipped_missing,
            select_on_ready,
        } = settled;
        if request.launch_generation() != Some(generation)
            || !self.manual_destination_matches(&pending_target, generation, handle, &target)
        {
            return Ok(());
        }
        let scope = self.manual_session_scope();
        let pid = i32::try_from(std::process::id()).context("process id is out of range")?;
        let mut record = match &target {
            ManualLaunchTarget::Main => ManualSessionRecord::main(
                self.brain.main_manual_session_id().clone(),
                request.session_plan().session().clone(),
            ),
            ManualLaunchTarget::Additional { record, .. } => ManualSessionRecord {
                agent_session: request.session_plan().session().clone(),
                ..record.clone()
            },
        };
        let saved_record = self
            .services
            .manual_sessions(&scope)?
            .into_iter()
            .find(|saved| saved.id == record.id);
        let saved = saved_record.is_some();
        if let Some(saved_record) = saved_record {
            record.name = saved_record.name;
        }
        let reserved_main = if matches!(target, ManualLaunchTarget::Main) {
            match self.brain.main_history() {
                super::history::MainHistoryState::Reserved(reservation) => {
                    Some(reservation.clone())
                }
                _ => None,
            }
        } else {
            None
        };
        if matches!(target, ManualLaunchTarget::Main) {
            let alert = if resumed_session_id.is_none() {
                if reserved_main.is_some() || saved {
                    Some(super::history::MAIN_REOPEN_MISSING_HISTORY.to_owned())
                } else if matches!(
                    self.brain.main_history(),
                    super::history::MainHistoryState::ClosedUnbound
                ) {
                    Some(super::history::MAIN_CLOSED_UNBOUND_FRESH.to_owned())
                } else if skipped_missing {
                    Some(
                        "⚠ couldn't find a session to resume; starting a new brain chat".to_owned(),
                    )
                } else {
                    None
                }
            } else {
                None
            };
            self.status.set_alert(alert);
        }
        if resumed_session_id.is_some() {
            if let Some(reservation) = &reserved_main {
                anyhow::ensure!(
                    self.services.reuse_reserved_main(reservation)?,
                    "reserved Main session is no longer owned by this process"
                );
            } else {
                anyhow::ensure!(
                    SessionStore::claim(
                        &self.services,
                        &record.agent_session,
                        record.id.as_str(),
                        pid,
                        &scope
                    )?,
                    "manual session is already in use"
                );
                if !saved && let Err(error) = self.services.attach_manual_session(&record, &scope) {
                    if let Err(release_error) =
                        SessionStore::release(&self.services, record.id.as_str())
                    {
                        crate::logging::log(format!(
                            "manual session attach rollback release failed error={release_error:#}"
                        ));
                    }
                    return Err(error);
                }
            }
        } else if saved {
            self.services
                .replace_manual_session(&record.id, &record.agent_session, pid, &scope)?;
        } else {
            self.services
                .register_fresh_manual_session(&record, pid, &scope)?;
        }
        if reserved_main.is_some() && resumed_session_id.is_none() {
            self.release_reserved_main_claim();
            // The fresh session now holds Main's mapping, so the reserved session
            // is gone and quit must not checked-release it.
            self.brain
                .set_main_history(super::history::MainHistoryState::FirstAdoption);
        }
        let cleanup_kind = match (reserved_main, resumed_session_id.is_some()) {
            (Some(original), true) => ManualCleanupKind::ReservedReuse {
                original: Box::new(original),
                stopped_nonce: None,
            },
            _ if saved => ManualCleanupKind::SavedClaimedOrReplaced,
            (_, true) => ManualCleanupKind::AttachedResumed,
            _ if matches!(target, ManualLaunchTarget::Main) => ManualCleanupKind::FreshMain,
            _ => ManualCleanupKind::FreshAdditional,
        };

        let (spawn, binding) = controller.issue_spawn(prepared);
        self.brain.retain_manual_spawn(ManualSpawn {
            target: pending_target,
            generation,
            spawn,
            handoff: ManualHandoff {
                target,
                response_id,
                resumed_session_id,
                select_on_ready,
                prompt_started_turn: request
                    .initial_prompt()
                    .is_some_and(|prompt| !prompt.trim().is_empty()),
                cleanup: DeferredManualCleanup {
                    binding,
                    generation,
                    handle,
                    record,
                    pid,
                    scope,
                    kind: cleanup_kind,
                },
            },
        });
        Ok(())
    }

    pub(super) fn collect_manual_spawns(&mut self, quitting: bool) {
        while let Some(ready) = self.next_manual_spawn(quitting) {
            ready.settle();
        }
    }

    fn manual_destination_matches(
        &self,
        pending: &PendingLaunchTarget,
        generation: u64,
        handle: SessionHandle,
        target: &ManualLaunchTarget,
    ) -> bool {
        let Some(admission) = self.brain.admissions().find_by_tab(handle.tab) else {
            return false;
        };
        if admission.handle != handle || admission.phase == AdmissionPhase::Closing {
            return false;
        }
        match (pending, target) {
            (PendingLaunchTarget::Main, ManualLaunchTarget::Main) => {
                handle.tab == BrainTab::Main
                    && generation == handle.generation
                    && admission.kind == AdmissionKind::Main
                    && admission.phase == AdmissionPhase::Starting
                    && self.brain.main_controller().is_none()
            }
            (
                PendingLaunchTarget::Additional(key),
                ManualLaunchTarget::Additional { record, tab_id },
            ) => {
                key == record.id.as_str()
                    && matches!(handle.tab, BrainTab::Session(_))
                    && admission.kind == AdmissionKind::Manual(record.id.clone())
                    && tab_id.as_ref().map_or_else(
                        || {
                            generation == handle.generation
                                && admission.phase == AdmissionPhase::Starting
                                && self.brain.active_controller(handle.tab).is_none()
                        },
                        |id| {
                            handle.tab == BrainTab::Session(*id)
                                && matches!(
                                    admission.phase,
                                    AdmissionPhase::Starting | AdmissionPhase::Live
                                )
                        },
                    )
            }
            _ => false,
        }
    }
}

// Startup can unwind before TuiRuntime takes responsibility for ordered quit.
impl Drop for App {
    fn drop(&mut self) {
        if self.receiver.receiver_spawn_needs_teardown() {
            self.shutdown_receiver_runtime();
        }
        if self.brain.needs_spawn_teardown() {
            for error in self.cancel_pending_launches() {
                crate::logging::log(format!("launch cleanup during teardown failed: {error}"));
            }
        }
    }
}
