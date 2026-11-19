//! The stat-gated index: what capture last saw at each path.

use rusqlite::{Connection, OptionalExtension, params};

use super::Ledger;
use super::sql::{signed, unsigned};
use crate::model::{Digest, RelPath};

/// A captured path's stat fields and content digest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub size: u64,
    pub mtime_ns: i64,
    pub inode: u64,
    pub sha256: Digest,
}

impl Ledger {
    pub fn entry(&self, path: &RelPath) -> anyhow::Result<Option<Entry>> {
        Ok(self
            .conn
            .query_row(
                "SELECT size, mtime_ns, inode, sha256 FROM entries WHERE path = ?1",
                [path.as_str()],
                |row| {
                    Ok(Entry {
                        size: unsigned(row.get(0)?)?,
                        mtime_ns: row.get(1)?,
                        inode: unsigned(row.get(2)?)?,
                        sha256: row.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn put_entry(&mut self, path: &RelPath, entry: &Entry) -> anyhow::Result<()> {
        put(&self.conn, path, entry)
    }

    pub fn remove_entry(&mut self, path: &RelPath) -> anyhow::Result<()> {
        remove(&self.conn, path)
    }
}

pub(super) fn put(conn: &Connection, path: &RelPath, entry: &Entry) -> anyhow::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO entries (path, size, mtime_ns, inode, sha256)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            path.as_str(),
            signed(entry.size)?,
            entry.mtime_ns,
            signed(entry.inode)?,
            entry.sha256
        ],
    )?;
    Ok(())
}

pub(super) fn remove(conn: &Connection, path: &RelPath) -> anyhow::Result<()> {
    conn.execute("DELETE FROM entries WHERE path = ?1", [path.as_str()])?;
    Ok(())
}
