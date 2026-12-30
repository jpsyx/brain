//! Asynchronous controller preparation polling for claimed receiver runs.

use crate::state::ReceiverLaunchFailure;
use crate::tui::App;
use crate::tui::receiver::{DurableReceiverRun, ReceiverSessionRegistration};

impl App {
    #[cfg(test)]
    pub(in crate::tui::app_brain::receiver) fn drain_preparing_receiver_for_test(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            if !self.receiver_may_start() {
                return;
            }
            let run = self.receiver.take_durable_run();
            match run {
                DurableReceiverRun::Probing(probe) => {
                    let enabled = self.receiver.is_enabled();
                    self.poll_probing_receiver_run(probe, enabled);
                    if !self.receiver.durable_run_kind_is_preparing() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                DurableReceiverRun::Preparing(prep) => {
                    let enabled = self.receiver.is_enabled();
                    self.poll_preparing_receiver_run(prep, enabled);
                    if !self.receiver.durable_run_kind_is_preparing() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                DurableReceiverRun::Issued(issued) => {
                    // The deterministic fixture models one dispatch tick. A
                    // clock change in the transport belongs to its result, not
                    // to another concurrent claim renewal.
                    if issued.spawn.is_finished() {
                        self.poll_issued_receiver_run(issued);
                        break;
                    }
                    self.receiver
                        .store_durable_run(DurableReceiverRun::Issued(issued));
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                DurableReceiverRun::RecoveryProbing(probe) => {
                    let enabled = self.receiver.is_enabled();
                    self.poll_probing_recovery_run(probe, enabled);
                    if !self.receiver.durable_run_kind_is_preparing() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                DurableReceiverRun::RecoveryPreparing(prep) => {
                    let enabled = self.receiver.is_enabled();
                    self.poll_preparing_recovery_run(prep, enabled);
                    if !self.receiver.durable_run_kind_is_preparing() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                DurableReceiverRun::RecoveryIssued(issued) => {
                    if issued.spawn.is_finished() {
                        self.poll_issued_recovery_run(issued);
                        break;
                    }
                    self.receiver
                        .store_durable_run(DurableReceiverRun::RecoveryIssued(issued));
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                other => {
                    self.receiver.store_durable_run(other);
                    break;
                }
            }
        }
    }

    pub(in crate::tui::app_brain::receiver) fn poll_preparing_receiver_run(
        &mut self,
        mut prep: crate::tui::receiver::PreparingReceiverRun,
        receiver_enabled: bool,
    ) {
        if receiver_enabled && !self.receiver_may_start() {
            self.hold_receiver_launch(&prep.claimed);
            self.receiver
                .store_durable_run(DurableReceiverRun::Preparing(prep));
            return;
        }
        let handle = prep.handle;
        let current = self.brain.receiver_destination_matches(
            handle,
            prep.claimed.claim.job().id(),
            crate::tui::state::AdmissionPhase::Starting,
        );
        let gate = prep.authority.check(
            std::time::Instant::now(),
            receiver_enabled,
            handle.generation,
            current,
        );
        if gate != super::super::preparation::PreparationGate::Authorized {
            if gate == super::super::preparation::PreparationGate::PreparationBudgetExpired {
                self.release_receiver_launch(&prep.claimed);
            }
            let cat = crate::agent::classify_stage_failure(
                crate::agent::LaunchFailureStage::AuthorityLost,
            );
            crate::logging::log(format!(
                "receiver async preparation aborted category={} gate={gate:?}",
                cat.code()
            ));
            prep.pending.cancel();
            let _ = self.services.release_receiver_session(&prep.attribution);
            if current {
                self.retire_unattached_receiver_admission(handle);
            }
            return;
        }
        match self.authorize_receiver_owner_now(&prep.claimed.claim) {
            Ok(Some(_)) => {}
            Ok(None) => {
                prep.pending.cancel();
                let _ = self.services.release_receiver_session(&prep.attribution);
                self.retire_unattached_receiver_admission(handle);
                return;
            }
            Err(error) => {
                crate::logging::log(format!(
                    "receiver preparing claim validation failed: {error:#}"
                ));
                self.receiver
                    .store_durable_run(DurableReceiverRun::Preparing(prep));
                return;
            }
        }
        let Some(outcome) = prep.pending.try_poll() else {
            self.receiver
                .store_durable_run(DurableReceiverRun::Preparing(prep));
            return;
        };
        match outcome {
            Ok(crate::tui::receiver::PreparedReceiverController {
                controller,
                prepared,
            }) => {
                let (spawn, _binding) = issue_receiver_spawn(controller, prepared);
                self.receiver.store_durable_run(DurableReceiverRun::Issued(
                    crate::tui::receiver::IssuedReceiverRun {
                        handle,
                        claimed: prep.claimed,
                        attribution: prep.attribution,
                        staged_attachments: prep.staged_attachments,
                        authority: prep.authority,
                        spawn,
                        canceled: false,
                    },
                ));
            }
            Err(error) => {
                let registration =
                    ReceiverSessionRegistration::from_committed(&self.services, prep.attribution);
                crate::logging::log(format!(
                    "receiver async preparation failed: {}",
                    error.log_detail()
                ));
                let _ = registration.cleanup();
                self.retire_unattached_receiver_admission(handle);
                if let Err(error) =
                    self.retry_receiver_owner_now(&prep.claimed.claim, ReceiverLaunchFailure::Spawn)
                {
                    super::super::diag::failed("launch-retry", error.as_ref());
                }
            }
        }
    }
}

fn issue_receiver_spawn(
    controller: crate::agent::AgentController,
    prepared: crate::agent::PreparedLaunch,
) -> (crate::agent::IssuedSpawn, crate::agent::IssuedBinding) {
    controller.issue_spawn(prepared)
}
