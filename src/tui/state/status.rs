use std::time::Instant;

use chrono::NaiveDate;

use crate::tui::modal_state::FlashKind;
use crate::tui::update_notice::AvailableUpdate;

pub(crate) struct StatusStateInit {
    pub(crate) triage_day: NaiveDate,
    pub(crate) skip_daily_triage_check: bool,
    pub(crate) persistent_warning: Option<String>,
    pub(crate) sync_status_next_poll: Instant,
    pub(crate) last_seen_downstream_id: Option<i64>,
}

pub(crate) struct StatusState {
    triage_day: NaiveDate,
    triage_gate: Option<TriageGate>,
    skip_daily_triage_check: bool,
    flash: Option<FlashKind>,
    error: Option<String>,
    receiver_warning: Option<String>,
    sync_warning: Option<String>,
    persistent_warning: Option<String>,
    alert: Option<String>,
    sync_status: Option<String>,
    sync_status_next_poll: Instant,
    last_seen_downstream_id: Option<i64>,
    last_seen_apply_generation: Option<u64>,
    available_update: Option<AvailableUpdate>,
}

struct TriageGate {
    basis: TriageGateBasis,
    next_poll: Instant,
    refresh_complete: bool,
}

/// What the deferred daily-triage nudge waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TriageGateBasis {
    /// Legacy: a sync-journal row newer than this one.
    Journal(Option<i64>),
    /// v2: a remote check finished at or after `armed_ms` (epoch ms), or five
    /// seconds after `armed_at`.
    Engine { armed_ms: i64, armed_at: Instant },
}

/// One look at an armed triage gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TriageGateObservation {
    pub(crate) basis: TriageGateBasis,
    pub(crate) next_poll: Instant,
    pub(crate) refresh_complete: bool,
}

impl StatusState {
    pub(crate) fn new(init: StatusStateInit) -> Self {
        Self {
            triage_day: init.triage_day,
            triage_gate: None,
            skip_daily_triage_check: init.skip_daily_triage_check,
            flash: None,
            error: None,
            receiver_warning: init.persistent_warning.clone(),
            sync_warning: None,
            persistent_warning: init.persistent_warning,
            alert: None,
            sync_status: None,
            sync_status_next_poll: init.sync_status_next_poll,
            last_seen_downstream_id: init.last_seen_downstream_id,
            last_seen_apply_generation: None,
            available_update: None,
        }
    }

    #[must_use]
    pub(crate) fn triage_day(&self) -> NaiveDate {
        self.triage_day
    }

    pub(crate) fn set_triage_day(&mut self, day: NaiveDate) {
        self.triage_day = day;
    }

    pub(crate) fn arm_triage_gate(&mut self, seen_journal_id: Option<i64>, now: Instant) {
        self.arm_triage_gate_on(TriageGateBasis::Journal(seen_journal_id), now);
    }

    pub(crate) fn arm_triage_gate_on(&mut self, basis: TriageGateBasis, now: Instant) {
        self.triage_gate = Some(TriageGate {
            basis,
            next_poll: now,
            refresh_complete: false,
        });
    }

    #[must_use]
    pub(crate) fn triage_gate_observation(&self) -> Option<TriageGateObservation> {
        self.triage_gate.as_ref().map(|gate| TriageGateObservation {
            basis: gate.basis,
            next_poll: gate.next_poll,
            refresh_complete: gate.refresh_complete,
        })
    }

    #[must_use]
    #[cfg(test)]
    pub(crate) fn triage_seen_journal_id(&self) -> Option<i64> {
        match self.triage_gate.as_ref().map(|gate| gate.basis) {
            Some(TriageGateBasis::Journal(seen)) => seen,
            _ => None,
        }
    }

    #[must_use]
    #[cfg(test)]
    pub(crate) fn triage_refresh_complete(&self) -> bool {
        self.triage_gate
            .as_ref()
            .is_some_and(|gate| gate.refresh_complete)
    }

    #[must_use]
    pub(crate) fn triage_gate_is_armed(&self) -> bool {
        self.triage_gate.is_some()
    }

    pub(crate) fn mark_triage_refresh_complete(&mut self) {
        if let Some(gate) = self.triage_gate.as_mut() {
            gate.refresh_complete = true;
        }
    }

    pub(crate) fn delay_triage_gate_poll(&mut self, next_poll: Instant) {
        if let Some(gate) = self.triage_gate.as_mut() {
            gate.next_poll = next_poll;
        }
    }

    pub(crate) fn clear_triage_gate(&mut self) {
        self.triage_gate = None;
    }

    #[must_use]
    pub(crate) fn daily_triage_check_disabled(&self) -> bool {
        self.skip_daily_triage_check
    }

    #[must_use]
    pub(crate) fn toggle_daily_triage_check(&mut self) -> bool {
        self.skip_daily_triage_check = !self.skip_daily_triage_check;
        self.skip_daily_triage_check
    }

    #[cfg(test)]
    pub(crate) fn set_daily_triage_check_disabled(&mut self, disabled: bool) {
        self.skip_daily_triage_check = disabled;
    }

    #[must_use]
    pub(crate) fn flash(&self) -> Option<&FlashKind> {
        self.flash.as_ref()
    }

    pub(crate) fn set_flash(&mut self, flash: FlashKind) {
        self.flash = Some(flash);
    }

    pub(crate) fn clear_flash(&mut self) {
        self.flash = None;
    }

    #[must_use]
    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn set_error(&mut self, message: String) {
        let diagnostic = message.clone();
        self.set_error_with_diagnostic(message, &diagnostic);
    }

    /// Keep private user-facing details out of the run log.
    pub(crate) fn set_error_with_diagnostic(&mut self, message: String, diagnostic: &str) {
        if self.error.as_deref() != Some(message.as_str()) {
            crate::logging::log(format!("tui error banner: {diagnostic}"));
        }
        self.error = Some(message);
    }

    pub(crate) fn dismiss_error(&mut self) -> bool {
        self.error.take().is_some()
    }

    #[must_use]
    pub(crate) fn persistent_warning(&self) -> Option<&str> {
        self.persistent_warning.as_deref()
    }

    /// The v2 sync's standing warning, shown before the receiver's.
    pub(crate) fn set_sync_warning(&mut self, warning: Option<String>) {
        if self.sync_warning == warning {
            return;
        }
        self.sync_warning = warning;
        let parts: Vec<&str> = [
            self.sync_warning.as_deref(),
            self.receiver_warning.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect();
        self.persistent_warning = (!parts.is_empty()).then(|| parts.join("  "));
    }

    #[must_use]
    pub(crate) fn alert(&self) -> Option<&str> {
        self.alert.as_deref()
    }

    pub(crate) fn set_alert(&mut self, alert: Option<String>) {
        self.alert = alert;
    }

    pub(crate) fn clear_alert(&mut self) {
        self.alert = None;
    }

    #[must_use]
    pub(crate) fn sync_status(&self) -> Option<&str> {
        self.sync_status.as_deref()
    }

    pub(crate) fn set_sync_status(&mut self, sync_status: Option<String>) {
        self.sync_status = sync_status;
    }

    #[must_use]
    pub(crate) fn sync_poll_due(&self, now: Instant) -> bool {
        now >= self.sync_status_next_poll
    }

    pub(crate) fn schedule_next_sync_poll(&mut self, now: Instant) {
        self.schedule_next_sync_poll_in(now, crate::sync::freshness::STATUS_POLL_INTERVAL);
    }

    pub(crate) fn schedule_next_sync_poll_in(
        &mut self,
        now: Instant,
        interval: std::time::Duration,
    ) {
        self.sync_status_next_poll = now + interval;
    }

    #[cfg(test)]
    pub(crate) fn set_sync_poll_deadline(&mut self, deadline: Instant) {
        self.sync_status_next_poll = deadline;
    }

    #[must_use]
    pub(crate) fn last_seen_downstream_id(&self) -> Option<i64> {
        self.last_seen_downstream_id
    }

    pub(crate) fn record_downstream_id(&mut self, id: Option<i64>) {
        self.last_seen_downstream_id = id;
    }

    #[must_use]
    pub(crate) const fn last_seen_apply_generation(&self) -> Option<u64> {
        self.last_seen_apply_generation
    }

    pub(crate) const fn record_apply_generation(&mut self, generation: u64) {
        self.last_seen_apply_generation = Some(generation);
    }

    /// Returns the live update detected on disk, if newer than the running binary.
    #[must_use]
    pub(crate) const fn available_update(&self) -> Option<&AvailableUpdate> {
        self.available_update.as_ref()
    }

    /// Updates the detected live-update notice shown in the footer strip and command palette.
    pub(crate) fn set_available_update(&mut self, update: Option<AvailableUpdate>) {
        self.available_update = update;
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use crate::tui::modal_state::FlashKind;

    use super::{StatusState, StatusStateInit};

    fn status() -> StatusState {
        StatusState::new(StatusStateInit {
            triage_day: NaiveDate::from_ymd_opt(2026, 8, 21).expect("valid day"),
            skip_daily_triage_check: false,
            persistent_warning: Some("receiver phone is incomplete".to_owned()),
            sync_status_next_poll: std::time::Instant::now(),
            last_seen_downstream_id: Some(4),
        })
    }

    #[test]
    fn status_keeps_transient_and_persistent_messages_independent() {
        let mut status = status();
        status.set_flash(FlashKind::Error("could not refresh".to_owned()));
        status.set_alert(Some("daily triage is incomplete".to_owned()));
        status.set_sync_status(Some("pulling workspace".to_owned()));

        status.clear_flash();
        status.clear_alert();

        assert!(status.flash().is_none());
        assert!(status.alert().is_none());
        assert_eq!(
            status.persistent_warning(),
            Some("receiver phone is incomplete")
        );
        assert_eq!(status.sync_status(), Some("pulling workspace"));
    }

    #[test]
    fn the_sync_warning_comes_before_the_receiver_warning_and_clears() {
        let mut status = status();
        status.set_sync_warning(Some("⚠ 2 sync conflicts".to_owned()));
        assert_eq!(
            status.persistent_warning(),
            Some("⚠ 2 sync conflicts  receiver phone is incomplete")
        );

        status.set_sync_warning(None);
        assert_eq!(
            status.persistent_warning(),
            Some("receiver phone is incomplete")
        );
    }

    #[test]
    fn set_error_logs_the_banner_once_per_distinct_message() {
        let mut status = status();
        let logs = crate::logging::capture_logs(|| {
            status.set_error("disk full".to_owned());
            status.set_error("disk full".to_owned());
            status.set_error("network down".to_owned());
        });
        assert_eq!(
            logs,
            vec![
                "tui error banner: disk full".to_owned(),
                "tui error banner: network down".to_owned(),
            ]
        );
        assert_eq!(status.error(), Some("network down"));
    }

    #[test]
    fn status_owns_triage_gate_toggle_and_sync_poll_progress() {
        let mut status = status();
        let now = std::time::Instant::now();
        status.arm_triage_gate(Some(7), now);

        status.mark_triage_refresh_complete();
        status.schedule_next_sync_poll(now);
        status.record_downstream_id(Some(8));

        assert!(status.triage_refresh_complete());
        assert_eq!(status.triage_seen_journal_id(), Some(7));
        assert!(status.toggle_daily_triage_check());
        assert!(!status.sync_poll_due(now));
        assert_eq!(status.last_seen_downstream_id(), Some(8));
    }
}
