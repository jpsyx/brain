//! What the publish pump records: placements, this stream's segments, and
//! which blobs the remote holds.

use rusqlite::{OptionalExtension, params};

use super::sql::{parse_target, parse_value, signed, unsigned};
use super::{Ledger, read_meta, set_meta};
use crate::model::{Digest, RevisionId, Target, Value};

/// One blob an outbox revision refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboxBlob {
    pub rev: RevisionId,
    pub target: Target,
    pub sha256: Digest,
    pub len: u64,
}

/// One segment of this ledger's stream, as its head lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnSegment {
    pub first: u64,
    pub last: u64,
    /// The segment's remote key.
    pub name: String,
}

/// One segment of a placement: its remote key and its revisions with their
/// sequences.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub segment: String,
    pub revisions: Vec<(RevisionId, u64)>,
}

impl Ledger {
    /// Every blob an outbox revision refers to, in `ord` order.
    pub fn outbox_blobs(&self) -> anyhow::Result<Vec<OutboxBlob>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT o.rev, m.target, m.value FROM outbox o JOIN mutations m ON m.rev = o.rev
             ORDER BY o.ord, m.target",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get(0)?,
                parse_target(&row.get::<_, String>(1)?)?,
                parse_value(&row.get::<_, String>(2)?)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            if let (rev, target, Value::Blob { sha256, len }) = row? {
                out.push(OutboxBlob {
                    rev,
                    target,
                    sha256,
                    len,
                });
            }
        }
        Ok(out)
    }

    /// The sequence the next placed revision gets.
    pub fn next_seq(&self) -> anyhow::Result<u64> {
        read_meta(&self.conn, "next_seq")
    }

    /// Places outbox revisions in the given segments at the given sequences
    /// and moves `next_seq` past them, in one transaction. The sequences must
    /// run from `next_seq` without a gap, so none is skipped or reused.
    pub fn place(&mut self, placements: &[Placement]) -> anyhow::Result<()> {
        let tx = self.write()?;
        let mut next: u64 = read_meta(&tx, "next_seq")?;
        for placement in placements {
            for (rev, seq) in &placement.revisions {
                anyhow::ensure!(
                    *seq == next,
                    "revision {rev} would be placed at sequence {seq}, not {next}"
                );
                let changed = tx.execute(
                    "UPDATE outbox SET seq = ?1, segment = ?2 WHERE rev = ?3 AND seq IS NULL",
                    params![signed(*seq)?, placement.segment, rev],
                )?;
                anyhow::ensure!(changed == 1, "revision {rev} is not an unplaced outbox row");
                next += 1;
            }
        }
        set_meta(&tx, "next_seq", &next.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// The segments outbox revisions are placed in, by first sequence.
    pub fn placed_segments(&self) -> anyhow::Result<Vec<OwnSegment>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT MIN(seq), MAX(seq), segment FROM outbox WHERE segment IS NOT NULL
             GROUP BY segment ORDER BY MIN(seq)",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(OwnSegment {
                first: unsigned(row.get(0)?)?,
                last: unsigned(row.get(1)?)?,
                name: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The revisions placed in `segment`, by sequence.
    pub fn placed_in(&self, segment: &str) -> anyhow::Result<Vec<(u64, RevisionId)>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT seq, rev FROM outbox WHERE segment = ?1 ORDER BY seq")?;
        let rows =
            statement.query_map([segment], |row| Ok((unsigned(row.get(0)?)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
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

    /// True when this stream's segment `name` is known durable.
    pub fn has_own_segment(&self, name: &str) -> anyhow::Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM own_segments WHERE name = ?1", [name], |_| {
                Ok(())
            })
            .optional()?
            .is_some())
    }

    pub fn add_own_segment(&mut self, segment: &OwnSegment) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO own_segments (first, last, name) VALUES (?1, ?2, ?3)",
            params![signed(segment.first)?, signed(segment.last)?, segment.name],
        )?;
        Ok(())
    }

    /// A head naming `last_seq` is durable: every placed revision up to it
    /// gets its stream and sequence and leaves the outbox, in one transaction.
    /// Returns them.
    pub fn complete_through(&mut self, last_seq: u64) -> anyhow::Result<Vec<RevisionId>> {
        let stream = self.stream;
        let last_seq = signed(last_seq)?;
        let tx = self.write()?;
        let rows: Vec<(RevisionId, i64)> = {
            let mut statement =
                tx.prepare("SELECT rev, seq FROM outbox WHERE segment IS NOT NULL AND seq <= ?1")?;
            let rows = statement.query_map([last_seq], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        for (rev, seq) in &rows {
            tx.execute(
                "UPDATE revisions SET stream = ?1, seq = ?2 WHERE id = ?3",
                params![stream, seq, rev],
            )?;
        }
        tx.execute(
            "DELETE FROM outbox WHERE segment IS NOT NULL AND seq <= ?1",
            [last_seq],
        )?;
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
