//! Per digest: whether a staged copy exists and whether the remote holds it.

use rusqlite::{OptionalExtension, params};

use super::Ledger;
use super::sql::{signed, unsigned};
use crate::model::Digest;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blob {
    pub len: u64,
    /// A copy exists at `<staging>/objects/<aa>/<hex>`.
    pub staged: bool,
    /// Known durable at `objects/<aa>/<hex>` on the remote.
    pub remote: bool,
}

impl Ledger {
    pub fn blob(&self, sha256: Digest) -> anyhow::Result<Option<Blob>> {
        Ok(self
            .conn
            .query_row(
                "SELECT len, staged, remote FROM blobs WHERE sha256 = ?1",
                [sha256],
                |row| {
                    Ok(Blob {
                        len: unsigned(row.get(0)?)?,
                        staged: row.get(1)?,
                        remote: row.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn put_blob(&mut self, sha256: Digest, blob: &Blob) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO blobs (sha256, len, staged, remote) VALUES (?1, ?2, ?3, ?4)",
            params![sha256, signed(blob.len)?, blob.staged, blob.remote],
        )?;
        Ok(())
    }
}
