//! What the discover pump records: the revisions of one remote segment with
//! the cursor that consumed them, and the head last seen per stream.

use rusqlite::{Transaction, params};

use super::pending::upsert;
use super::registers::insert;
use super::sql::signed;
use super::{Cursor, Ledger, PendingKind};
use crate::model::{Revision, StreamId};

/// One remote segment being inserted, one revision at a time, in one
/// transaction. Dropping it without [`SegmentInsert::commit`] keeps nothing.
pub struct SegmentInsert<'a> {
    tx: Transaction<'a>,
    stream: StreamId,
    new: usize,
}

impl SegmentInsert<'_> {
    /// Inserts one revision of the segment and records its placement.
    pub fn insert(&mut self, revision: &Revision, seq: u64) -> anyhow::Result<()> {
        if insert(&self.tx, revision)? {
            self.new += 1;
        }
        self.tx.execute(
            "UPDATE revisions SET stream = ?1, seq = ?2 WHERE id = ?3 AND stream IS NULL",
            params![self.stream, signed(seq)?, revision.id],
        )?;
        Ok(())
    }

    /// Records the revision at `seq`, which this engine cannot read (C11),
    /// as an `unreadable_revision` row at `<stream>:<seq>`. The cursor still
    /// moves past it.
    pub fn unreadable(&mut self, seq: u64, detail: &str, now: i64) -> anyhow::Result<()> {
        upsert(
            &self.tx,
            &format!("{}:{seq}", self.stream),
            PendingKind::UnreadableRevision,
            detail,
            now,
        )
    }

    /// Moves the stream's cursor to `last` and commits. Returns how many
    /// revisions were new.
    pub fn commit(self, last: u64) -> anyhow::Result<usize> {
        self.tx.execute(
            "INSERT INTO cursors (stream, seq) VALUES (?1, ?2)
             ON CONFLICT (stream) DO UPDATE SET seq = excluded.seq",
            params![self.stream, signed(last)?],
        )?;
        self.tx.commit()?;
        Ok(self.new)
    }
}

impl Ledger {
    /// Starts inserting one segment of `stream`.
    pub fn insert_segment(&mut self, stream: StreamId) -> anyhow::Result<SegmentInsert<'_>> {
        Ok(SegmentInsert {
            tx: self.write()?,
            stream,
            new: 0,
        })
    }

    /// Records the head of `stream` as consumed at this modification time and
    /// size, keeping its sequence.
    pub fn set_head_seen(
        &mut self,
        stream: StreamId,
        mod_time_ms: i64,
        size: u64,
    ) -> anyhow::Result<()> {
        let seq = self.cursor(stream)?.map_or(0, |cursor| cursor.seq);
        self.set_cursor(
            stream,
            &Cursor {
                seq,
                head_mtime_ms: Some(mod_time_ms),
                head_size: Some(size),
            },
        )
    }
}
