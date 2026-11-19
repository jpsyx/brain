//! How model types are stored: ids as raw bytes, targets and values as their
//! canonical JSON text.

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};

use crate::model::{Digest, ReplicaId, RevisionId, StreamId, Target, Value, canonical_bytes};

impl ToSql for Digest {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::Borrowed(ValueRef::Blob(&self.0)))
    }
}

impl FromSql for Digest {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let bytes = value.as_blob()?;
        <[u8; 32]>::try_from(bytes)
            .map(Self)
            .map_err(|_| FromSqlError::InvalidBlobSize {
                expected_size: 32,
                blob_size: bytes.len(),
            })
    }
}

impl ToSql for RevisionId {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        self.0.to_sql()
    }
}

impl FromSql for RevisionId {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Digest::column_result(value).map(Self)
    }
}

macro_rules! uuid_sql {
    ($name:ident) => {
        impl ToSql for $name {
            fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                Ok(ToSqlOutput::Borrowed(ValueRef::Blob(self.0.as_bytes())))
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                let bytes = value.as_blob()?;
                uuid::Uuid::from_slice(bytes)
                    .map(Self)
                    .map_err(|_| FromSqlError::InvalidBlobSize {
                        expected_size: 16,
                        blob_size: bytes.len(),
                    })
            }
        }
    };
}

uuid_sql!(ReplicaId);
uuid_sql!(StreamId);

/// A value's canonical JSON, as the ledger stores it.
pub(super) fn value_text(value: &Value) -> anyhow::Result<String> {
    let bytes = canonical_bytes(&serde_json::to_value(value)?)?;
    Ok(String::from_utf8(bytes)?)
}

pub(super) fn parse_value(text: &str) -> rusqlite::Result<Value> {
    serde_json::from_str(text).map_err(|why| conversion(why.into()))
}

pub(super) fn parse_target(key: &str) -> rusqlite::Result<Target> {
    serde_json::from_str(key).map_err(|why| conversion(why.into()))
}

/// A stored integer that must fit a `u64`.
pub(super) fn unsigned(value: i64) -> rusqlite::Result<u64> {
    u64::try_from(value).map_err(|why| conversion(why.into()))
}

/// A `u64` as SQLite's signed integer.
pub(super) fn signed(value: u64) -> anyhow::Result<i64> {
    Ok(i64::try_from(value)?)
}

fn conversion(why: Box<dyn std::error::Error + Send + Sync>) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, why)
}
