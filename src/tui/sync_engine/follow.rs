//! The app's side of a routing change (M7.6 B2): it applies the planner's
//! changes. Legacy services are left as a request the runtime applies,
//! since the runtime owns their handles.

use super::mode::{Change, LegacyRequest, SyncMode, plan};
use crate::tui::App;
use crate::tui::runtime::builder::startup_sync_plan;
use crate::tui::state::TriageGateBasis;

impl App {
    /// Startup: the workspace's mode, routed from `Off` with `startup` set,
    /// and today's immediate nudge check when nothing syncs. Returns the
    /// mode. The binding is read through the same source as every later
    /// check, so its stamp is recorded once.
    pub(crate) fn start_sync_routing(&mut self) -> SyncMode {
        let mode = self
            .services
            .read_sync_mode(self.context.command())
            .unwrap_or(SyncMode::Off);
        let now = self.services.monotonic_now();
        self.services.schedule_sync_mode_check(now + super::STATUS_POLL);
        self.route_sync_to(mode, true);
        if mode == SyncMode::Off
            && startup_sync_plan(false, self.status.daily_triage_check_disabled()).check_now
        {
            self.check_daily_triage();
        }
        mode
    }

    /// One look at the binding, at most every `STATUS_POLL`, and the
    /// planner's changes when it moved (M7.6 B2).
    pub(crate) fn follow_sync_mode(&mut self) {
        let now = self.services.monotonic_now();
        if !self.services.sync_mode_check_due(now) {
            return;
        }
        self.services.schedule_sync_mode_check(now + super::STATUS_POLL);
        let Some(to) = self.services.read_sync_mode(self.context.command()) else {
            return;
        };
        self.route_sync_to(to, false);
    }

    /// Routes sync to `to` and applies what the planner says it takes.
    pub(crate) fn route_sync_to(&mut self, to: SyncMode, startup: bool) {
        let from = self.services.sync_routing();
        let (next, changes) = plan(from, to, false, startup);
        if next != from || !changes.is_empty() {
            crate::logging::log(format!("sync routing {from:?} -> {next:?}: {changes:?}"));
        }
        self.services.set_sync_routing(next);
        self.apply_sync_changes(&changes);
    }

    /// The legacy request the runtime has not applied yet.
    pub(crate) const fn take_legacy_request(&mut self) -> Option<LegacyRequest> {
        self.services.take_legacy_request()
    }

    fn apply_sync_changes(&mut self, changes: &[Change]) {
        for change in changes {
            match *change {
                Change::StartEngine { startup: true } => self.start_sync_engine(),
                Change::StartEngine { startup: false } => self.engage_sync_engine_mid_session(),
                Change::StartLegacy { startup } => self.start_legacy_sync(startup),
                Change::StopLegacy => self.services.request_legacy(LegacyRequest::Stop),
                Change::RouteReceiverToEngine => {
                    if self.receiver.disarm_sync_gate() {
                        crate::logging::log(
                            "receiver freshness: the legacy wait moves to the new engine",
                        );
                    }
                }
                Change::ReleaseReceiverWait => {
                    self.receiver.disarm_sync_gate();
                    self.receiver.clear_engine_freshness_request();
                    self.status.set_sync_status(None);
                }
            }
        }
    }

    /// The engine mid-session: arms nothing, but a nudge still waiting on
    /// the legacy journal waits on the engine instead, since that journal
    /// never advances under protocol 2.
    fn engage_sync_engine_mid_session(&mut self) {
        self.engage_sync_engine();
        let on_journal = self
            .status
            .triage_gate_observation()
            .is_some_and(|gate| matches!(gate.basis, TriageGateBasis::Journal(_)));
        if on_journal {
            let armed_at = self.services.monotonic_now();
            let armed_ms = self.services.utc_now().timestamp_millis();
            self.status
                .arm_triage_gate_on(TriageGateBasis::Engine { armed_ms, armed_at }, armed_at);
        }
    }

    /// At startup the nudge waits for a journal row newer than the one seen
    /// before the startup pull (read here, before the runtime spawns it).
    fn start_legacy_sync(&mut self, startup: bool) {
        if startup
            && startup_sync_plan(true, self.status.daily_triage_check_disabled()).arm_refresh
        {
            let seen = self
                .services
                .latest_successful_downstream_id(self.context.workspace().paths());
            self.arm_triage_gate(seen, std::time::Instant::now());
        }
        self.services.request_legacy(LegacyRequest::Start);
    }
}
