//! Retry custody for preparations proven never handed to a transport.

use std::sync::PoisonError;

use super::handle::Ownership;
use super::model::LaunchRow;
use super::schema::RecordError;

impl Ownership {
    pub(super) fn abandon(&self, expected: LaunchRow) {
        self.0
            .abandoned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(expected);
        if let Err(error) = self.retry_abandoned() {
            crate::logging::log(format!("ownership preparation cleanup pending: {error:?}"));
        }
    }

    /// Retry exact never-spawned claims independently of the discarded worker
    /// or controller. Unreadable or lost records retain custody until the original
    /// returns; changed rows and replacement records confer no cleanup authority.
    pub(crate) fn retry_abandoned(&self) -> Result<(), RecordError> {
        let mut pending = self
            .0
            .abandoned
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut failure = None;
        pending.retain(|expected| {
            match self.with_record(|record| record.clear_prepared(expected)) {
                Ok(cleared) => {
                    if cleared {
                        self.home().guards().remove(&expected.launch_nonce);
                    }
                    false
                }
                Err(RecordError::Lost | RecordError::Damaged(_)) => true,
                Err(error) => {
                    failure = Some(error);
                    true
                }
            }
        });
        drop(pending);
        failure.map_or(Ok(()), Err)
    }
}
