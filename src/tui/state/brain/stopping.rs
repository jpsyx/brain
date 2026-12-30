//! Refused controllers keep exact tab custody while shutdown runs off-thread.

use super::{
    BrainPanelState, PendingLaunchTarget,
    admission::{AdmissionKind, AdmissionPhase, AdmissionRecord},
};
use crate::agent::{AgentController, AgentError};
use crate::tui::model::BrainTab;
use std::sync::{
    Arc, Mutex,
    mpsc::{Receiver, TryRecvError},
};

enum Suspended {
    Main(AgentController),
    Session(super::sessions::SuspendedSession),
}

impl Suspended {
    fn controller_mut(&mut self) -> &mut AgentController {
        match self {
            Self::Main(controller) => controller,
            Self::Session(tab) => tab.controller_mut(),
        }
    }
}

pub(super) struct RefusedStop {
    record: AdmissionRecord,
    ownership_nonce: Option<String>,
    controller: Arc<Mutex<Option<Suspended>>>,
    worker: Receiver<bool>,
    shutdown_complete: bool,
    receiver: Option<super::ReceiverRunObservation>,
}

impl RefusedStop {
    pub(super) fn is_target(&self, target: &PendingLaunchTarget) -> bool {
        if self.shutdown_complete {
            return false;
        }
        match (&self.record.kind, target) {
            (AdmissionKind::Main, PendingLaunchTarget::Main) => true,
            (AdmissionKind::Manual(id), PendingLaunchTarget::Additional(other)) => {
                id.as_str() == other
            }
            (AdmissionKind::Skill(key), PendingLaunchTarget::Skill(other)) => key == other,
            _ => false,
        }
    }

    fn start(controller: &Arc<Mutex<Option<Suspended>>>) -> Receiver<bool> {
        let controller = Arc::clone(controller);
        crate::tui::app_ownership::in_background("brain-refused-stop", move || {
            let result = {
                let mut guard = controller
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(suspended) = guard.as_mut() else {
                    return false;
                };
                let controller = suspended.controller_mut();
                let result = controller
                    .shutdown()
                    .map(|()| !controller.has_pending_cleanup());
                drop(guard);
                result
            };
            match result {
                Ok(complete) => complete,
                Err(error) => {
                    crate::logging::log(format!(
                        "refused launch shutdown pending: {}",
                        error.log_detail()
                    ));
                    false
                }
            }
        })
    }

    fn take(&self) -> Option<Suspended> {
        self.controller
            .try_lock()
            .unwrap_or_else(|error| match error {
                std::sync::TryLockError::Poisoned(error) => error.into_inner(),
                std::sync::TryLockError::WouldBlock => {
                    unreachable!("worker returned before releasing custody")
                }
            })
            .take()
    }
}

impl BrainPanelState {
    pub(in crate::tui) fn begin_refused_stop(&mut self, record: AdmissionRecord) -> bool {
        let receiver = self
            .session_tabs
            .receiver_run_observations()
            .into_iter()
            .find(|tab| record.handle.tab == BrainTab::Session(tab.id));
        let suspended = match record.handle.tab {
            BrainTab::Main => self.main.take().map(Suspended::Main),
            BrainTab::Session(id) => self.session_tabs.suspend(id).map(Suspended::Session),
        };
        let Some(mut suspended) = suspended else {
            return false;
        };
        let ownership_nonce = suspended
            .controller_mut()
            .watched_launch()
            .map(|launch| launch.nonce);
        let _ = self.admissions.mark_closing(record.handle);
        let controller = Arc::new(Mutex::new(Some(suspended)));
        let worker = RefusedStop::start(&controller);
        self.refused_stops.push(RefusedStop {
            record,
            ownership_nonce,
            controller,
            worker,
            shutdown_complete: false,
            receiver,
        });
        true
    }

    pub(in crate::tui) fn is_refused_stopping(&self, tab: BrainTab) -> bool {
        self.refused_stops
            .iter()
            .any(|stop| stop.record.handle.tab == tab && !stop.shutdown_complete)
    }

    pub(super) fn stopping_receiver_observations(
        &self,
    ) -> impl Iterator<Item = super::ReceiverRunObservation> + '_ {
        self.refused_stops
            .iter()
            .filter(|stop| !stop.shutdown_complete)
            .filter_map(|stop| {
                stop.receiver
                    .as_ref()
                    .map(|tab| super::ReceiverRunObservation {
                        id: tab.id,
                        job_id: tab.job_id,
                        instance: tab.instance.clone(),
                        exited: false,
                    })
            })
    }

    pub(in crate::tui) fn poll_refused_stops(&mut self) -> Vec<(AdmissionRecord, Option<String>)> {
        let mut completed = Vec::new();
        for mut stop in std::mem::take(&mut self.refused_stops) {
            if !stop.shutdown_complete {
                match stop.worker.try_recv() {
                    Err(TryRecvError::Empty) => {
                        self.refused_stops.push(stop);
                        continue;
                    }
                    Ok(false) | Err(TryRecvError::Disconnected) => {
                        stop.worker = RefusedStop::start(&stop.controller);
                        self.refused_stops.push(stop);
                        continue;
                    }
                    Ok(true) => stop.shutdown_complete = true,
                }
            }
            if self.restore_refused_stop(&stop) {
                completed.push((stop.record, stop.ownership_nonce));
            } else {
                // Keep the entire old slot for orderly cleanup, never in a new admission.
                self.refused_stops.push(stop);
            }
        }
        completed
    }

    fn restore_refused_stop(&mut self, stop: &RefusedStop) -> bool {
        let current = self.admissions.find_by_tab(stop.record.handle.tab);
        if !current.is_some_and(|entry| {
            entry.handle == stop.record.handle
                && entry.kind == stop.record.kind
                && entry.phase == AdmissionPhase::Closing
        }) {
            return false;
        }
        let occupied = match stop.record.handle.tab {
            BrainTab::Main => self.main.is_some(),
            BrainTab::Session(id) => self
                .session_tabs
                .controllers()
                .any(|(found, _)| found == id),
        };
        if occupied {
            return false;
        }
        match stop.take() {
            Some(Suspended::Main(controller)) => self.main = Some(controller),
            Some(Suspended::Session(tab)) => self.session_tabs.restore(tab),
            None => return false,
        }
        true
    }

    /// Only orderly quit waits. The event loop uses `poll_refused_stops`.
    pub(in crate::tui) fn restore_refused_stops_for_shutdown(&mut self) {
        for mut stop in std::mem::take(&mut self.refused_stops) {
            if !stop.shutdown_complete {
                stop.shutdown_complete = stop.worker.recv().unwrap_or(false);
            }
            if !stop.shutdown_complete || !self.restore_refused_stop(&stop) {
                self.refused_stops.push(stop);
            }
        }
    }

    pub(super) fn shutdown_detached_refused_stops(&mut self) -> Vec<AgentError> {
        let mut errors = Vec::new();
        self.refused_stops.retain_mut(|stop| {
            if stop.shutdown_complete {
                return false;
            }
            let result = {
                let mut guard = stop
                    .controller
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(suspended) = guard.as_mut() else {
                    return false;
                };
                let controller = suspended.controller_mut();
                let result = controller
                    .shutdown()
                    .map(|()| !controller.has_pending_cleanup());
                drop(guard);
                result
            };
            match result {
                Ok(true) => false,
                result => {
                    errors.push(result.err().unwrap_or_else(|| {
                        AgentError::Frontend(
                            "refused controller still has pending cleanup after shutdown"
                                .to_owned(),
                        )
                    }));
                    true
                }
            }
        });
        errors
    }
}
