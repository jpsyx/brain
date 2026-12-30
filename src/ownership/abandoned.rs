//! Retry custody for preparations proven never handed to a transport.

use std::sync::PoisonError;

use super::handle::Ownership;
use super::model::LaunchRow;
use super::schema::RecordError;

impl Ownership {
    pub(crate) fn has_abandoned(&self) -> bool {
        !self
            .0
            .abandoned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    pub(super) fn abandon(&self, expected: LaunchRow) {
        self.0
            .abandoned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(expected);
    }

    /// Retry exact never-spawned claims independently of the discarded worker
    /// or controller. Unreadable or lost records retain custody until the original
    /// returns; changed rows and replacement records confer no cleanup authority.
    pub(crate) fn retry_abandoned(&self) -> Result<(), RecordError> {
        // Keep custody in the queue until checked cleanup finishes, but never
        // make a later enqueue wait for record I/O or another drain.
        let pending = self
            .0
            .abandoned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut failure = None;
        for expected in pending {
            match self.with_record(|record| record.clear_prepared(&expected)) {
                Ok(cleared) => {
                    if cleared {
                        self.home().guards().remove(&expected.launch_nonce);
                    }
                    self.0
                        .abandoned
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .retain(|pending| pending != &expected);
                }
                Err(RecordError::Lost | RecordError::Damaged(_)) => {}
                Err(error) => {
                    failure = Some(error);
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }
}
