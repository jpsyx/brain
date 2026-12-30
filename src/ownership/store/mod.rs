//! Short transactions on the ownership record. No probe or wait runs in here.

mod claims;
mod launches;
mod read;
mod tuis;
mod updates;

pub use claims::{ClaimOutcome, Expected};
pub use read::Contents;

use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::ownership::schema::{Record, RecordError};

impl Record {
    fn read_checked<T>(
        &self,
        read: impl FnOnce(&Connection) -> Result<T, RecordError>,
    ) -> Result<T, RecordError> {
        self.checked(|conn| {
            let transaction = conn.unchecked_transaction()?;
            read::validate_integrity(&transaction)?;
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
            let transaction = write_transaction(conn)?;
            let result = write(&transaction)?;
            transaction.commit()?;
            Ok(result)
        })
    }
}

fn write_transaction(conn: &Connection) -> Result<Transaction<'_>, RecordError> {
    let transaction = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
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
