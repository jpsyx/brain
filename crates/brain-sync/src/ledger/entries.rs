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
        // Cached: a reconcile asks once per file.
        let mut statement = self
            .conn
            .prepare_cached("SELECT size, mtime_ns, inode, sha256 FROM entries WHERE path = ?1")?;
        Ok(statement
            .query_row([path.as_str()], |row| {
                Ok(Entry {
                    size: unsigned(row.get(0)?)?,
                    mtime_ns: row.get(1)?,
                    inode: unsigned(row.get(2)?)?,
                    sha256: row.get(3)?,
                })
            })
            .optional()?)
    }

    /// Every path whose entry has this digest.
    pub fn entries_with(&self, sha256: Digest) -> anyhow::Result<Vec<(RelPath, Entry)>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT path, size, mtime_ns, inode FROM entries WHERE sha256 = ?1 ORDER BY path",
        )?;
        let rows = statement.query_map([sha256], |row| {
            Ok((
                row.get::<_, String>(0)?,
                Entry {
                    size: unsigned(row.get(1)?)?,
                    mtime_ns: row.get(2)?,
                    inode: unsigned(row.get(3)?)?,
                    sha256,
                },
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (path, entry) = row?;
            out.push((RelPath::new(&path)?, entry));
        }
        Ok(out)
    }

    /// Every captured path, sorted.
    pub fn entry_paths(&self) -> anyhow::Result<Vec<RelPath>> {
        let mut statement = self
            .conn
            .prepare("SELECT path FROM entries ORDER BY path")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(RelPath::new(&row?)?);
        }
        Ok(out)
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
