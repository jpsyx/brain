//! Single-owner admission and unattached retirement for receiver attempts at
//! the probe boundary.

use crate::server::receiver::Channel;
use crate::state::ReceiverJobId;
use crate::tui::App;
use crate::tui::model::SessionHandle;
use crate::tui::state::AdmissionKind;

#[must_use]
pub(super) fn receiver_tab_title(channel: Channel) -> String {
    format!(
        "Receiver · {}",
        match channel {
            Channel::Sms => "SMS",
            Channel::Email => "Email",
        }
    )
}

impl App {
    /// Admit a `Starting` receiver tab at probe entry (reserving its
    /// `SessionTabId` and monotonic generation) without stealing user focus.
    pub(super) fn admit_receiver_attempt(
        &mut self,
        job_id: ReceiverJobId,
        channel: Channel,
    ) -> Result<SessionHandle, String> {
        let old_handles = self.brain.projected_handles();
        let title = receiver_tab_title(channel);
        let handle = self
            .brain
            .admissions_mut()
            .admit_session(AdmissionKind::Receiver(job_id), title)
            .map_err(|err| format!("receiver admission failed: {err:?}"))?;
        self.reconcile_brain_after_change(&old_handles);
        Ok(handle)
    }

    /// Retire a receiver admission that never attached a live controller
    /// (probe/prep abort, error, owner loss, or orderly shutdown).
    pub(super) fn retire_unattached_receiver_admission(&mut self, handle: SessionHandle) {
        let old_handles = self.brain.projected_handles();
        if self.brain.admissions_mut().remove(handle).is_some() {
            self.reconcile_brain_after_change(&old_handles);
        }
    }

    /// Whether `handle` is still the live/starting admitted receiver handle.
    #[must_use]
    pub(super) fn receiver_admission_matches(&self, handle: SessionHandle) -> bool {
        self.brain.admissions().handle_for_tab(handle.tab) == Some(handle)
    }
}
