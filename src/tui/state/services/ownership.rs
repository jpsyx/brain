//! TUI ownership maintenance stays behind the service aggregate.

use super::AppServices;
use crate::tui::app_ownership::OwnershipWork;

impl AppServices {
    pub(crate) fn ownership_work(&mut self) -> &mut OwnershipWork {
        &mut self.ownership
    }
    pub(crate) const fn ownership_recovered(&self) -> bool {
        self.ownership.recovery_finished()
    }
    pub(crate) fn ownership_is_usable(&self) -> bool {
        self.ownership.record_is_usable()
    }
    #[cfg(test)]
    pub(crate) const fn ownership_maintenance_pending_for_test(&self) -> bool {
        self.ownership.maintenance_pending_for_test()
    }
    #[cfg(test)]
    pub(crate) fn set_ownership_work_for_test(&mut self, ownership: OwnershipWork) {
        self.ownership = ownership;
    }
    #[cfg(test)]
    pub(crate) fn set_db_ownership_for_test(
        &mut self,
        ownership: crate::ownership::handle::Ownership,
    ) {
        self.db.set_ownership_for_test(ownership);
    }
}
