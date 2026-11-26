//! What documents need from the ledger (plan unit M3.2, contracts 5.3 and
//! 5.4): their cells on disk, adoption of a cell, the guarded write's
//! journal and commit, and settling a document that needs no write.

use std::collections::BTreeSet;

use anyhow::Context;
use rusqlite::{Connection, OptionalExtension, params};

use super::Ledger;
use super::entries::Entry;
use super::local::{set_disk, set_entry, show_matching};
use super::registers::record_local_in;
use super::sql::{parse_target, parse_value, signed, unsigned, value_text};
use crate::model::{RelPath, Revision, RevisionId, Target, Value};
use crate::table::Cells;

/// A document file's fingerprint before a guarded write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prior {
    pub size: u64,
    pub mtime_ns: i64,
    pub inode: u64,
}

/// One guarded document write in flight: journaled before the adapter
/// writes, removed when the write commits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentWrite {
    pub path: RelPath,
    /// The cells the write was asked for.
    pub desired: Cells,
    /// The file as it was before the write. `None`: it was absent.
    pub prior: Option<Prior>,
    /// What the adapter wrote, once it returned.
    pub written: Option<Cells>,
    /// The file right after the adapter wrote it. `None`: absent, or not
    /// written yet.
    pub after: Option<Prior>,
    /// When the row was written, ms since the epoch.
    pub started: i64,
}

impl Ledger {
    /// The document's cells as last known on disk, `Deleted` ones included.
    pub fn doc_disk(&self, doc: &RelPath) -> anyhow::Result<Cells> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT target, value FROM disk WHERE doc = ?1")?;
        let rows = statement.query_map([doc.as_str()], |row| {
            Ok((
                parse_target(&row.get::<_, String>(0)?)?,
                parse_value(&row.get::<_, String>(1)?)?,
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every document with a cell on disk, sorted.
    pub fn disk_docs(&self) -> anyhow::Result<Vec<RelPath>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT DISTINCT doc FROM disk WHERE doc IS NOT NULL AND value <> ?1 ORDER BY doc",
        )?;
        let rows = statement.query_map([value_text(&Value::Deleted)?], |row| {
            row.get::<_, String>(0)
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(RelPath::new(&row?)?);
        }
        Ok(out)
    }

    /// The files and rows on disk: what the delete guard measures a pass
    /// against.
    pub fn live_entities(&self) -> anyhow::Result<usize> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM disk
             WHERE (doc IS NULL AND value <> ?1) OR (target LIKE '{\"row\":%' AND value = ?2)",
            params![value_text(&Value::Deleted)?, value_text(&Value::Present)?],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(count)?)
    }

    /// True when a known mutation on `target` observed `rev`.
    pub fn observed_on(&self, target: &Target, rev: RevisionId) -> anyhow::Result<bool> {
        Ok(self.observed_set(target)?.contains(&rev))
    }

    /// Every revision a known mutation on `target` observed.
    pub fn observed_set(&self, target: &Target) -> anyhow::Result<BTreeSet<RevisionId>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT rev FROM observed WHERE target = ?1")?;
        let rows = statement.query_map([target.key()], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The documents with a `Row` candidate that deletes its row, sorted.
    pub fn docs_with_deleted_rows(&self) -> anyhow::Result<Vec<RelPath>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT DISTINCT c.doc FROM candidates c
             JOIN mutations m ON m.target = c.target AND m.rev = c.rev
             WHERE c.target LIKE '{\"row\":%' AND m.value = ?1 ORDER BY c.doc",
        )?;
        let rows = statement.query_map([value_text(&Value::Deleted)?], |row| {
            row.get::<_, String>(0)
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(RelPath::new(&row?)?);
        }
        Ok(out)
    }

    /// Adoption of a cell (contract 5.3): capture found the current winner's
    /// value on disk. `disk` is the value and `shown` every candidate with
    /// it.
    pub fn adopt(&mut self, target: &Target, value: &Value) -> anyhow::Result<()> {
        let tx = self.write()?;
        set_disk(&tx, target, value)?;
        tx.execute("DELETE FROM shown WHERE target = ?1", [target.key()])?;
        show_matching(&tx, target, value)?;
        tx.commit()?;
        Ok(())
    }

    /// A document needs no write: each of its dirty targets shows every
    /// candidate whose value its disk value is, and none stays dirty.
    pub fn settle_document(&mut self, doc: &RelPath) -> anyhow::Result<()> {
        let tx = self.write()?;
        let dirty: Vec<(String, Option<String>)> = {
            let mut statement = tx.prepare_cached(
                "SELECT d.target, k.value FROM dirty d
                 LEFT JOIN disk k ON k.target = d.target WHERE d.doc = ?1",
            )?;
            let rows = statement.query_map([doc.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        for (key, value) in dirty {
            if let Some(value) = value {
                show_matching(&tx, &parse_target(&key)?, &parse_value(&value)?)?;
            }
        }
        tx.execute("DELETE FROM dirty WHERE doc = ?1", [doc.as_str()])?;
        tx.commit()?;
        Ok(())
    }

    /// The fills an adapter wrote (contract 5.9) are on disk, although the
    /// write's journal row is dropped: each gets `disk` its empty text and
    /// `shown` every candidate, as a finished write gives it, so capture
    /// never publishes it (M3 review).
    pub fn keep_fills(&mut self, fills: &Cells) -> anyhow::Result<()> {
        let tx = self.write()?;
        for (target, value) in fills {
            set_disk(&tx, target, value)?;
            show_all(&tx, &target.key())?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Journals a guarded write before the adapter writes, replacing any
    /// row the document had.
    pub fn begin_document(&mut self, write: &DocumentWrite) -> anyhow::Result<()> {
        let prior = write.prior.as_ref();
        self.conn.execute(
            "INSERT OR REPLACE INTO documents
               (path, desired, prior_size, prior_mtime_ns, prior_inode, started)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                write.path.as_str(),
                cells_text(&write.desired)?,
                prior.map(|prior| signed(prior.size)).transpose()?,
                prior.map(|prior| prior.mtime_ns),
                prior.map(|prior| signed(prior.inode)).transpose()?,
                write.started,
            ],
        )?;
        if let Some(written) = &write.written {
            self.wrote_document(&write.path, written, write.after)?;
        }
        Ok(())
    }

    /// Journals what the adapter wrote and the file's fingerprint right
    /// after, before the write commits.
    pub fn wrote_document(
        &mut self,
        doc: &RelPath,
        written: &Cells,
        after: Option<Prior>,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE documents SET written = ?2, after_size = ?3, after_mtime_ns = ?4,
               after_inode = ?5 WHERE path = ?1",
            params![
                doc.as_str(),
                cells_text(written)?,
                after.map(|after| signed(after.size)).transpose()?,
                after.map(|after| after.mtime_ns),
                after.map(|after| signed(after.inode)).transpose()?,
            ],
        )?;
        Ok(())
    }

    /// Every journaled document write, by path.
    pub fn document_writes(&self) -> anyhow::Result<Vec<DocumentWrite>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT path, desired, prior_size, prior_mtime_ns, prior_inode, started,
               written, after_size, after_mtime_ns, after_inode
             FROM documents ORDER BY path",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                read_prior(row, 2)?,
                row.get::<_, i64>(5)?,
                row.get::<_, Option<String>>(6)?,
                read_prior(row, 7)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (path, desired, prior, started, written, after) = row?;
            let unreadable = || format!("the document journal of {path} is unreadable");
            out.push(DocumentWrite {
                desired: parse_cells(&desired).with_context(unreadable)?,
                written: written
                    .as_deref()
                    .map(parse_cells)
                    .transpose()
                    .with_context(unreadable)?,
                path: RelPath::new(&path)?,
                prior,
                after,
                started,
            });
        }
        Ok(out)
    }

    /// Removes the journal row of `doc`: its write did not happen.
    pub fn drop_document_write(&mut self, doc: &RelPath) -> anyhow::Result<()> {
        self.conn
            .execute("DELETE FROM documents WHERE path = ?1", [doc.as_str()])?;
        Ok(())
    }

    /// The guarded write of `doc` put `written` on disk (contract 5.3, a
    /// materialize write): every target of the document that is on disk or
    /// written gets `disk` the written value (`Deleted` when absent); a
    /// written cell shows every candidate, one left out shows only the
    /// candidates that delete it; then `edits`, the adapter's domain-rule
    /// changes, are recorded as local revisions; the file's entry is
    /// `entry`; nothing of the document stays dirty, and its journal row is
    /// gone. A document created where none was is a join's install (M6.3).
    /// One transaction.
    pub fn finish_document(
        &mut self,
        doc: &RelPath,
        written: &Cells,
        edits: &[Revision],
        entry: Option<&Entry>,
    ) -> anyhow::Result<()> {
        let replica = self.replica;
        let tx = self.write()?;
        let mut targets: BTreeSet<Target> = written.keys().cloned().collect();
        for key in on_disk_or_candidate(&tx, doc)? {
            targets.insert(parse_target(&key)?);
        }
        // Prepared once for every target the document ever had.
        for target in &targets {
            let key = target.key();
            let value = written.get(target);
            if value.is_none() && !has_disk(&tx, &key)? {
                continue;
            }
            set_disk(&tx, target, value.unwrap_or(&Value::Deleted))?;
            if value.is_some() {
                show_all(&tx, &key)?;
            } else {
                tx.prepare_cached("DELETE FROM shown WHERE target = ?1")?
                    .execute([&key])?;
                show_matching(&tx, target, &Value::Deleted)?;
            }
        }
        for revision in edits {
            record_local_in(&tx, replica, revision)?;
        }
        set_entry(&tx, doc, entry)?;
        if !written.is_empty() && super::join::creates_document(&tx, doc)? {
            super::join::note_install_in(&tx, doc)?;
        }
        tx.execute("DELETE FROM dirty WHERE doc = ?1", [doc.as_str()])?;
        tx.execute("DELETE FROM documents WHERE path = ?1", [doc.as_str()])?;
        tx.commit()?;
        Ok(())
    }
}

/// `shown(target)` becomes every candidate of the target keyed `key`.
fn show_all(conn: &Connection, key: &str) -> anyhow::Result<()> {
    conn.prepare_cached("DELETE FROM shown WHERE target = ?1")?
        .execute([key])?;
    conn.prepare_cached(
        "INSERT INTO shown (target, rev) SELECT target, rev FROM candidates WHERE target = ?1",
    )?
    .execute([key])?;
    Ok(())
}

fn cells_text(cells: &Cells) -> anyhow::Result<String> {
    let pairs: Vec<(&Target, &Value)> = cells.iter().collect();
    Ok(serde_json::to_string(&pairs)?)
}

fn parse_cells(text: &str) -> anyhow::Result<Cells> {
    let pairs: Vec<(Target, Value)> = serde_json::from_str(text)?;
    Ok(pairs.into_iter().collect())
}

/// The fingerprint in the three columns from `first`, `None` when NULL.
fn read_prior(row: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<Option<Prior>> {
    Ok(
        match (row.get(first)?, row.get(first + 1)?, row.get(first + 2)?) {
            (Some(size), Some(mtime_ns), Some(inode)) => Some(Prior {
                size: unsigned(size)?,
                mtime_ns,
                inode: unsigned(inode)?,
            }),
            _ => None,
        },
    )
}

fn on_disk_or_candidate(conn: &Connection, doc: &RelPath) -> anyhow::Result<Vec<String>> {
    let mut statement = conn.prepare_cached(
        "SELECT target FROM disk WHERE doc = ?1 UNION SELECT target FROM candidates WHERE doc = ?1",
    )?;
    let rows = statement.query_map([doc.as_str()], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn has_disk(conn: &Connection, key: &str) -> anyhow::Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM disk WHERE target = ?1")?
        .query_row([key], |row| row.get::<_, i64>(0))
        .optional()?
        .is_some())
}
