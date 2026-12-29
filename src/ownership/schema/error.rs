//! Error types and user-facing messages for the per-boot ownership record.

/// The ownership record could not be used.
#[derive(Debug)]
pub enum RecordError {
    /// Unsafe path, foreign owner, newer schema, or not a database.
    Damaged(String),
    /// This boot had a record, and the file at its path is not that one. What
    /// it protected is unknown, so nothing may be claimed until the next boot.
    Lost,
    /// Anything that may pass, such as a busy file.
    Unavailable(String),
}

pub(in crate::ownership) const DAMAGED: &str =
    "Brain's ownership record is damaged. Restart this computer to start a new one.";
pub(in crate::ownership) const LOST: &str = "Brain lost its record of running conversations. Agents that are \
     running continue, but no other one can start until you restart this computer.";
pub(in crate::ownership) const BUSY: &str = "Brain's ownership record is busy. Try again.";

impl std::fmt::Display for RecordError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Damaged(_) => formatter.write_str(DAMAGED),
            Self::Lost => formatter.write_str(LOST),
            Self::Unavailable(_) => formatter.write_str(BUSY),
        }
    }
}

impl std::error::Error for RecordError {}

impl From<rusqlite::Error> for RecordError {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase, Unknown};
        // SQLite refuses to write through a connection whose file was deleted
        // or replaced. It does so only without a write-ahead log.
        if error
            .sqlite_error()
            .is_some_and(|found| found.extended_code == rusqlite::ffi::SQLITE_READONLY_DBMOVED)
        {
            return Self::Lost;
        }
        if matches!(
            error,
            rusqlite::Error::FromSqlConversionFailure(..)
                | rusqlite::Error::InvalidColumnType(..)
                | rusqlite::Error::IntegralValueOutOfRange(..)
                | rusqlite::Error::Utf8Error(..)
                | rusqlite::Error::SqlInputError { .. }
        ) {
            return Self::Damaged(error.to_string());
        }
        match error.sqlite_error_code() {
            Some(DatabaseCorrupt | NotADatabase | Unknown) => Self::Damaged(error.to_string()),
            _ => Self::Unavailable(error.to_string()),
        }
    }
}

impl From<std::io::Error> for RecordError {
    fn from(error: std::io::Error) -> Self {
        Self::Unavailable(error.to_string())
    }
}
