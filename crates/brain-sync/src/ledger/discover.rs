//! What the discover pump records: the revisions of one remote segment with
//! the cursor that consumed them, and the head last seen per stream.

use rusqlite::params;

use super::registers::insert;
use super::sql::signed;
use super::{Cursor, Ledger};
use crate::model::{Revision, StreamId};

impl Ledger {
    /// Inserts one segment's revisions, records their placement, and moves the
    /// stream's cursor to `last`, in one transaction. Returns how many
    /// revisions were new.
    pub fn apply_segment(
        &mut self,
        stream: StreamId,
        revisions: &[(Revision, u64)],
        last: u64,
    ) -> anyhow::Result<usize> {
        let tx = self.write()?;
        let mut new = 0;
        for (revision, seq) in revisions {
            if insert(&tx, revision)? {
                new += 1;
            }
            tx.execute(
                "UPDATE revisions SET stream = ?1, seq = ?2 WHERE id = ?3 AND stream IS NULL",
                params![stream, signed(*seq)?, revision.id],
            )?;
        }
        tx.execute(
            "INSERT INTO cursors (stream, seq) VALUES (?1, ?2)
             ON CONFLICT (stream) DO UPDATE SET seq = excluded.seq",
            params![stream, signed(last)?],
        )?;
        tx.commit()?;
        Ok(new)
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
