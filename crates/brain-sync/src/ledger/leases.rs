//! Editor protection (plan unit M5.8, contract 5.4): the `leases` rows. A
//! client adds and removes them through a [`Board`]; the engine reads them
//! before it installs a path and removes the ones whose process is gone.

use rusqlite::{Connection, params};

use super::registers::next_mark;
use super::{Board, Ledger};
use crate::model::{RelPath, Target};

impl Board {
    /// Adds a lease of `path` by `owner`. A lease already there is kept.
    pub fn add_lease(&self, path: &str, owner: &str, created: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO leases (path, owner, created) VALUES (?1, ?2, ?3)",
            params![path, owner, created],
        )?;
        Ok(())
    }

    /// Removes the lease of `path` by `owner`; returns how many went.
    pub fn remove_lease(&self, path: &str, owner: &str) -> anyhow::Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM leases WHERE path = ?1 AND owner = ?2",
            params![path, owner],
        )?)
    }

    /// Every lease as `(path, owner)`, by path and owner.
    pub fn lease_rows(&self) -> anyhow::Result<Vec<(String, String)>> {
        read_leases(&self.conn)
    }
}

impl Ledger {
    /// Every lease as `(path, owner)`, by path and owner.
    pub fn lease_rows(&self) -> anyhow::Result<Vec<(String, String)>> {
        read_leases(&self.conn)
    }

    /// The owners of the leases of `path`.
    pub fn lease_owners(&self, path: &str) -> anyhow::Result<Vec<String>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT owner FROM leases WHERE path = ?1 ORDER BY owner")?;
        let rows = statement.query_map([path], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn remove_lease(&mut self, path: &str, owner: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "DELETE FROM leases WHERE path = ?1 AND owner = ?2",
            params![path, owner],
        )?;
        Ok(())
    }

    /// Makes every target of `path` with a candidate dirty again: its file,
    /// or each cell of the document at `path`. Resolve then looks at them,
    /// so an install a lease held back is planned again.
    pub fn redirty_path(&mut self, path: &RelPath) -> anyhow::Result<()> {
        let tx = self.write()?;
        let mark = next_mark(&tx)?;
        tx.execute(
            "INSERT INTO dirty (target, doc, mark)
             SELECT DISTINCT target, doc, ?1 FROM candidates WHERE target = ?2 OR doc = ?3
             ON CONFLICT (target) DO UPDATE SET mark = excluded.mark",
            params![mark, Target::File(path.clone()).key(), path.as_str()],
        )?;
        tx.commit()?;
        Ok(())
    }
}

/// Every lease on `conn` as `(path, owner)`, by path and owner.
pub(super) fn read_leases(conn: &Connection) -> anyhow::Result<Vec<(String, String)>> {
    let mut statement =
        conn.prepare_cached("SELECT path, owner FROM leases ORDER BY path, owner")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}
