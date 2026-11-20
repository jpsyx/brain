//! What conflicts need from the ledger (plan unit M3.1, contract 5.3): the
//! targets in conflict, and recording a restore or a dismissal.

use anyhow::bail;
use rusqlite::params;

use super::Ledger;
use super::registers::{append_outbox, insert};
use super::sql::{parse_target, signed, value_text};
use crate::model::{Revision, Target, Value};

impl Ledger {
    /// Every target whose candidates hold two or more distinct values,
    /// sorted.
    pub fn conflicted_targets(&self) -> anyhow::Result<Vec<Target>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT c.target FROM candidates c
             JOIN mutations m ON m.target = c.target AND m.rev = c.rev
             GROUP BY c.target HAVING COUNT(DISTINCT m.value) > 1
             ORDER BY c.target",
        )?;
        let rows = statement.query_map([], |row| parse_target(&row.get::<_, String>(0)?))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Records a revision this replica wrote to restore a candidate or
    /// dismiss a conflict, and appends it to the outbox. Unlike a capture,
    /// the disk value and the shown set stay as they are: the disk does not
    /// hold the chosen value yet, and resolve writes it or finds it there.
    ///
    /// A chosen blob that a placed revision on the same target carries is
    /// durable on the remote, so publishing never waits to upload it.
    /// Returns false, changing nothing, when the revision is already known.
    pub fn record_choice(&mut self, revision: &Revision) -> anyhow::Result<bool> {
        if revision.replica != self.replica {
            bail!(
                "revision {} is by replica {}, not this ledger's {}",
                revision.id,
                revision.replica,
                self.replica,
            );
        }
        let tx = self.write()?;
        if !insert(&tx, revision)? {
            return Ok(false);
        }
        for mutation in &revision.mutations {
            let Value::Blob { sha256, len } = mutation.value else {
                continue;
            };
            tx.execute(
                "INSERT INTO blobs (sha256, len, staged, remote)
                 SELECT ?1, ?2, 0, 1 WHERE EXISTS (
                   SELECT 1 FROM mutations m JOIN revisions r ON r.id = m.rev
                   WHERE m.target = ?3 AND m.value = ?4 AND r.stream IS NOT NULL)
                 ON CONFLICT (sha256) DO UPDATE SET remote = 1",
                params![
                    sha256,
                    signed(len)?,
                    mutation.target.key(),
                    value_text(&mutation.value)?
                ],
            )?;
        }
        append_outbox(&tx, revision.id)?;
        tx.commit()?;
        Ok(true)
    }
}
