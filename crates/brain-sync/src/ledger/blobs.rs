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

    /// Every blob recorded as staged.
    pub fn staged_blobs(&self) -> anyhow::Result<Vec<Digest>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT sha256 FROM blobs WHERE staged = 1")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Records that the staged copy of `sha256` is gone.
    pub fn unstage_blob(&mut self, sha256: Digest) -> anyhow::Result<()> {
        self.conn
            .execute("UPDATE blobs SET staged = 0 WHERE sha256 = ?1", [sha256])?;
        Ok(())
    }

    /// Records `sha256`'s row. A SHA-1 genesis recorded for it is kept.
    pub fn put_blob(&mut self, sha256: Digest, blob: &Blob) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO blobs (sha256, len, staged, remote) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (sha256) DO UPDATE
             SET len = excluded.len, staged = excluded.staged, remote = excluded.remote",
            params![sha256, signed(blob.len)?, blob.staged, blob.remote],
        )?;
        Ok(())
    }
}
