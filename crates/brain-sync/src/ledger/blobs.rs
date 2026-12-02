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
        let newly_remote = blob.remote && self.blob(sha256)?.is_some_and(|before| !before.remote);
        self.conn.execute(
            "INSERT INTO blobs (sha256, len, staged, remote) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (sha256) DO UPDATE
             SET len = excluded.len, staged = excluded.staged, remote = excluded.remote",
            params![sha256, signed(blob.len)?, blob.staged, blob.remote],
        )?;
        self.newly_remote += u64::from(newly_remote);
        Ok(())
    }

    /// How many recorded blobs this connection has turned remote, by any
    /// route: an upload, a repair, or a download of the same content (M7.6
    /// B5). A blob an outbox revision names always has a row (capture records
    /// it before the revision, a choice with it, and no row is ever deleted),
    /// so a revision that becomes ready always moves this count; placement
    /// runs again only when it, or something else it reads, moved.
    #[must_use]
    pub const fn newly_remote(&self) -> u64 {
        self.newly_remote
    }
}
