use crate::manual_session::ManualSessionRole;
use crate::tui::App;

use super::ManualLaunchTarget;

impl App {
    pub(crate) fn restore_manual_sessions(&mut self) {
        let Some(mut records) = self.brain.take_manual_sessions_to_restore() else {
            crate::logging::log("manual session restore skipped: nothing to restore");
            return;
        };
        crate::logging::log(format!(
            "manual session restore start records={}",
            records.len()
        ));
        let mut restored = 0_usize;
        let mut failed = 0_usize;
        if !self
            .brain
            .main_controller()
            .is_some_and(|controller| controller.is_alive().unwrap_or(false))
        {
            match self.launch_manual_session(ManualLaunchTarget::Main, None) {
                Ok(()) => restored += 1,
                Err(error) => {
                    failed += 1;
                    self.brain.failed_sessions_mut().record(
                        crate::tui::state::FailedSessionTarget::Main,
                        crate::manual_session::MAIN_SESSION_TITLE,
                        "Main could not start",
                    );
                    self.report_manual_launch_error(&error);
                }
            }
        }
        records.sort_by_key(|record| record.position);
        for record in records {
            if record.role == ManualSessionRole::Main
                || self
                    .brain
                    .manual_session_observations()
                    .iter()
                    .any(|tab| tab.manual_session_id == record.id)
            {
                continue;
            }
            let record_id = record.id.clone();
            let record_title = record.name.as_str().to_owned();
            match self.launch_manual_session(
                ManualLaunchTarget::Additional {
                    record,
                    tab_id: None,
                },
                None,
            ) {
                Ok(()) => restored += 1,
                Err(error) => {
                    failed += 1;
                    self.brain.failed_sessions_mut().record(
                        crate::tui::state::FailedSessionTarget::Additional(record_id),
                        record_title,
                        "Session could not start",
                    );
                    self.report_manual_launch_error(&error);
                }
            }
        }
        crate::logging::log(format!(
            "manual session restore complete restored={restored} failed={failed}"
        ));
    }

    pub(crate) fn release_manual_session_locks(&self) -> anyhow::Result<()> {
        let scope = self.manual_session_scope();
        let owned = self.brain.owned_manual_session_ids();
        let mut errors = Vec::new();
        for id in owned {
            let result = match self.brain.main_history() {
                super::history::MainHistoryState::Reserved(reservation)
                    if reservation.record.id == id =>
                {
                    self.services.release_manual_session_checked(
                        &reservation.record.id,
                        &reservation.record.agent_session,
                        reservation.pid,
                        &reservation.scope,
                    )
                }
                _ => self.services.release_manual_session(&id, &scope),
            };
            if let Err(error) = result {
                crate::logging::log(format!(
                    "manual session lock release failed error={error:#}"
                ));
                errors.push(error.to_string());
            }
        }
        anyhow::ensure!(
            errors.is_empty(),
            "manual session lock release failed: {}",
            errors.join("; ")
        );
        Ok(())
    }
}
