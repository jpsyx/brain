//! What the publish pump records: placements, this stream's segments, and
//! which blobs the remote holds.

use rusqlite::params;

use super::sql::{parse_value, signed, unsigned};
use super::{Ledger, read_meta, set_meta};
use crate::model::{Digest, RevisionId, Value};

/// One segment of this ledger's stream, as its head lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnSegment {
    pub first: u64,
    pub last: u64,
    /// The segment's remote key.
    pub name: String,
}

impl Ledger {
    /// Every blob an outbox revision refers to, in `ord` order.
    pub fn outbox_blobs(&self) -> anyhow::Result<Vec<(RevisionId, Digest)>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT o.rev, m.value FROM outbox o JOIN mutations m ON m.rev = o.rev
             ORDER BY o.ord, m.target",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((row.get(0)?, parse_value(&row.get::<_, String>(1)?)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            if let (rev, Value::Blob { sha256, .. }) = row? {
                out.push((rev, sha256));
            }
        }
        Ok(out)
    }

    /// The sequence the next placed revision gets.
    pub fn next_seq(&self) -> anyhow::Result<u64> {
        read_meta(&self.conn, "next_seq")
    }

    /// Places outbox revisions in `segment` at the given sequences and moves
    /// `next_seq` past them, in one transaction.
    pub fn place(&mut self, placed: &[(RevisionId, u64)], segment: &str) -> anyhow::Result<()> {
        let tx = self.write()?;
        let mut next: u64 = read_meta(&tx, "next_seq")?;
        for (rev, seq) in placed {
            let changed = tx.execute(
                "UPDATE outbox SET seq = ?1, segment = ?2 WHERE rev = ?3 AND seq IS NULL",
                params![signed(*seq)?, segment, rev],
            )?;
            anyhow::ensure!(changed == 1, "revision {rev} is not an unplaced outbox row");
            next = next.max(seq + 1);
        }
        set_meta(&tx, "next_seq", &next.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// The newest `limit` segments of this stream, oldest first.
    pub fn own_segments(&self, limit: usize) -> anyhow::Result<Vec<OwnSegment>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT first, last, name FROM own_segments ORDER BY first DESC LIMIT ?1",
        )?;
        let rows = statement.query_map([signed(limit as u64)?], |row| {
            Ok(OwnSegment {
                first: unsigned(row.get(0)?)?,
                last: unsigned(row.get(1)?)?,
                name: row.get(2)?,
            })
        })?;
        let mut out: Vec<OwnSegment> = rows.collect::<Result<_, _>>()?;
        out.reverse();
        Ok(out)
    }

    pub fn add_own_segment(&mut self, segment: &OwnSegment) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO own_segments (first, last, name) VALUES (?1, ?2, ?3)",
            params![signed(segment.first)?, signed(segment.last)?, segment.name],
        )?;
        Ok(())
    }

    /// The head naming `segment` is durable: its revisions get their stream
    /// and sequence and leave the outbox, in one transaction. Returns them.
    pub fn complete_segment(&mut self, segment: &str) -> anyhow::Result<Vec<RevisionId>> {
        let stream = self.stream;
        let tx = self.write()?;
        let rows: Vec<(RevisionId, i64)> = {
            let mut statement = tx.prepare("SELECT rev, seq FROM outbox WHERE segment = ?1")?;
            let rows = statement.query_map([segment], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        for (rev, seq) in &rows {
            tx.execute(
                "UPDATE revisions SET stream = ?1, seq = ?2 WHERE id = ?3",
                params![stream, seq, rev],
            )?;
        }
        tx.execute("DELETE FROM outbox WHERE segment = ?1", [segment])?;
        tx.commit()?;
        Ok(rows.into_iter().map(|(rev, _)| rev).collect())
    }

    /// The remote now holds these blobs.
    pub fn mark_remote(&mut self, digests: &[Digest]) -> anyhow::Result<()> {
        let tx = self.write()?;
        for digest in digests {
            tx.execute("UPDATE blobs SET remote = 1 WHERE sha256 = ?1", [digest])?;
        }
        tx.commit()?;
        Ok(())
    }
}
