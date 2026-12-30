use rusqlite::params;

use crate::ownership::model::LaunchRow;
use crate::ownership::schema::{Record, RecordError};
use crate::ownership::updates::Change;

impl Record {
    pub(in crate::ownership) fn apply_current(
        &mut self,
        expected: &LaunchRow,
        change: &Change,
        active: impl FnOnce() -> bool,
    ) -> Result<bool, RecordError> {
        self.checked_mut(|conn| {
            let transaction = super::write_transaction(conn)?;
            let current = super::read::launch(&transaction, &expected.launch_nonce)?;
            let completed = if !current.is_some_and(|owner| owner.launch == *expected) {
                false
            } else if !active() {
                true
            } else {
                match change {
                    Change::ReleaseReservation => super::claims::delete_launch(
                        &transaction, &expected.launch_nonce, expected.revision,
                    )?,
                    Change::Title(title) if expected.tab_title == *title => true,
                    Change::Title(title) => transaction.execute(
                        "UPDATE launches SET tab_title = ?1, revision = revision + 1, updated_at = ?2
                         WHERE launch_nonce = ?3 AND tui_id = ?4 AND revision = ?5",
                        params![title, super::now(), expected.launch_nonce,
                            expected.tui_id.to_string(), expected.revision],
                    )? == 1,
                }
            };
            transaction.commit()?;
            Ok(completed)
        })
    }
}
