//! Short transactions on the ownership record. No probe or wait runs in here.

mod claims;
mod launches;
mod read;
mod tuis;
mod updates;

pub use claims::{ClaimOutcome, Expected};
pub use read::Contents;

use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::ownership::schema::{Record, RecordError, RecordFile};

impl Record {
    fn read_checked<T>(
        &self,
        read: impl FnOnce(&Connection) -> Result<T, RecordError>,
    ) -> Result<T, RecordError> {
        self.checked(|conn| {
            let transaction = begin(conn, &self.file, TransactionBehavior::Deferred)?;
            let result = read(&transaction)?;
            transaction.commit()?;
            Ok(result)
        })
    }

    fn write_checked<T>(
        &self,
        write: impl FnOnce(&Connection) -> Result<T, RecordError>,
    ) -> Result<T, RecordError> {
        self.checked(|conn| {
            let transaction = begin(conn, &self.file, TransactionBehavior::Immediate)?;
            let result = write(&transaction)?;
            transaction.commit()?;
            Ok(result)
        })
    }

    /// For a write that decides itself whether and when to commit.
    fn transact<T>(
        &mut self,
        write: impl FnOnce(Transaction<'_>) -> Result<T, RecordError>,
    ) -> Result<T, RecordError> {
        self.checked_mut(|conn, file| write(begin(conn, file, TransactionBehavior::Immediate)?))
    }
}

/// The only way into a transaction here. A connection outlives what it was opened
/// on, so each one first proves that this is still the record, and an intact one.
fn begin<'conn>(
    conn: &'conn Connection,
    file: &RecordFile,
    behavior: TransactionBehavior,
) -> Result<Transaction<'conn>, RecordError> {
    let transaction = Transaction::new_unchecked(conn, behavior)?;
    file.require_identity(&transaction)?;
    read::validate_integrity(&transaction)?;
    Ok(transaction)
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}
