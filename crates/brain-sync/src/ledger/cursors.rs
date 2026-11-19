//! Per remote stream: the last sequence consumed and the head last seen.

use rusqlite::{OptionalExtension, params};

use super::Ledger;
use super::sql::{signed, unsigned};
use crate::model::StreamId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub seq: u64,
    pub head_mtime_ms: Option<i64>,
    pub head_size: Option<u64>,
}

impl Ledger {
    pub fn cursor(&self, stream: StreamId) -> anyhow::Result<Option<Cursor>> {
        Ok(self
            .conn
            .query_row(
                "SELECT seq, head_mtime_ms, head_size FROM cursors WHERE stream = ?1",
                [stream],
                |row| {
                    Ok(Cursor {
                        seq: unsigned(row.get(0)?)?,
                        head_mtime_ms: row.get(1)?,
                        head_size: row.get::<_, Option<i64>>(2)?.map(unsigned).transpose()?,
                    })
                },
            )
            .optional()?)
    }

    pub fn set_cursor(&mut self, stream: StreamId, cursor: &Cursor) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO cursors (stream, seq, head_mtime_ms, head_size)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                stream,
                signed(cursor.seq)?,
                cursor.head_mtime_ms,
                cursor.head_size.map(signed).transpose()?
            ],
        )?;
        Ok(())
    }
}
