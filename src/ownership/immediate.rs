//! Interactive transitions use the same validated record without waiting for it.

use std::sync::{MutexGuard, TryLockError};
use std::time::Duration;

use super::handle::Ownership;
use super::schema::{Record, RecordError};

#[cfg(test)]
mod tests;

struct Immediate<'a> {
    record: MutexGuard<'a, Record>,
    previous: Duration,
}

impl<'a> Immediate<'a> {
    fn new(record: MutexGuard<'a, Record>) -> Result<Self, RecordError> {
        let previous = record
            .conn
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))?;
        Ok(Self {
            record,
            previous: Duration::from_millis(previous),
        })
    }
}

impl Drop for Immediate<'_> {
    fn drop(&mut self) {
        if self.record.conn.busy_timeout(self.previous).is_err() {
            crate::logging::log("ownership busy timeout restoration failed");
        }
    }
}

impl Ownership {
    pub(super) fn try_with_record<T>(
        &self,
        run: impl FnOnce(&mut Record) -> Result<T, RecordError>,
    ) -> Result<T, RecordError> {
        let mut immediate = Immediate::new(match self.0.record.try_lock() {
            Ok(record) => record,
            Err(TryLockError::Poisoned(error)) => error.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(RecordError::Busy),
        })?;
        immediate.record.conn.busy_timeout(Duration::ZERO)?;
        self.record_file().require_current()?;
        let value = run(&mut immediate.record)?;
        drop(immediate);
        self.record_file().require_current()?;
        Ok(value)
    }
}
