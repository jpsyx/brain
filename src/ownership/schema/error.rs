//! Error types and user-facing messages for the per-boot ownership record.

/// The ownership record could not be used.
#[derive(Debug)]
pub enum RecordError {
    /// A concurrent reader or writer is using the record. Retry without changing custody.
    Busy,
    /// Unsafe path, foreign owner, newer schema, or not a database.
    Damaged(String),
    /// This boot had a record, and either its file or the private note naming
    /// it no longer matches. Nothing may be claimed until the original pair is
    /// back or the computer restarts.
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
            Self::Busy | Self::Unavailable(_) => formatter.write_str(BUSY),
        }
    }
}

impl std::error::Error for RecordError {}

/// Describe a failure for the log, which names no file. `SQLite` adds the path
/// to the message of a failed open.
fn detail(error: &rusqlite::Error) -> String {
    match error {
        rusqlite::Error::SqliteFailure(failure, _)
            if failure.code == rusqlite::ErrorCode::CannotOpen =>
        {
            failure.to_string()
        }
        rusqlite::Error::InvalidPath(_) => "invalid path".to_owned(),
        _ => error.to_string(),
    }
}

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
            return Self::Damaged(detail(&error));
        }
        match error.sqlite_error_code() {
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
                Self::Busy
            }
            Some(DatabaseCorrupt | NotADatabase | Unknown) => Self::Damaged(detail(&error)),
            _ => Self::Unavailable(detail(&error)),
        }
    }
}

impl From<std::io::Error> for RecordError {
    fn from(error: std::io::Error) -> Self {
        Self::Unavailable(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::{Connection, OpenFlags};

    use super::RecordError;

    #[test]
    fn a_failed_open_is_explained_without_naming_the_file() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("missing/record.db");
        let error =
            Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap_err();
        assert!(error.to_string().contains("record.db"), "{error}");

        let error = RecordError::from(error);

        let detail = format!("{error:?}");
        assert!(matches!(error, RecordError::Unavailable(_)), "{detail}");
        assert!(detail.contains("open"), "{detail}");
        assert!(!detail.contains("record.db"), "{detail}");
    }
}
