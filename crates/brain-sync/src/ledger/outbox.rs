//! Local revisions not yet published, in the order they were recorded.

use std::collections::BTreeSet;

use rusqlite::OptionalExtension;

use super::sql::{signed, unsigned};
use super::{Ledger, read_meta};
use crate::model::{RevisionId, Target};

/// One unpublished local revision. `seq` and `segment` are set together when
/// the revision is placed in a segment of this ledger's stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboxRow {
    pub rev: RevisionId,
    pub ord: u64,
    pub seq: Option<u64>,
    pub segment: Option<String>,
}

impl Ledger {
    /// The first outbox row whose `ord` is at least `ord`.
    pub fn outbox_from(&self, ord: u64) -> anyhow::Result<Option<OutboxRow>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT rev, ord, seq, segment FROM outbox WHERE ord >= ?1 ORDER BY ord LIMIT 1",
        )?;
        Ok(statement.query_row([signed(ord)?], read_row).optional()?)
    }

    /// The `ord` the next local revision gets. It changes with every one.
    pub fn next_ord(&self) -> anyhow::Result<u64> {
        read_meta(&self.conn, "next_ord")
    }

    /// The outbox revisions not placed yet that change `target`: a new
    /// revision of it waits for them (contract M2.5, placement).
    pub fn unplaced_on(&self, target: &Target) -> anyhow::Result<BTreeSet<RevisionId>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT m.rev FROM mutations m JOIN outbox o ON o.rev = m.rev
             WHERE m.target = ?1 AND o.seq IS NULL",
        )?;
        let rows = statement.query_map([target.key()], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The outbox in `ord` order.
    pub fn outbox(&self) -> anyhow::Result<Vec<OutboxRow>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT rev, ord, seq, segment FROM outbox ORDER BY ord")?;
        let rows = statement.query_map([], read_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<OutboxRow> {
    Ok(OutboxRow {
        rev: row.get(0)?,
        ord: unsigned(row.get(1)?)?,
        seq: row.get::<_, Option<i64>>(2)?.map(unsigned).transpose()?,
        segment: row.get(3)?,
    })
}
