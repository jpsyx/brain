//! Local revisions not yet published, in the order they were recorded.

use super::Ledger;
use super::sql::unsigned;
use crate::model::RevisionId;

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
    /// The outbox in `ord` order.
    pub fn outbox(&self) -> anyhow::Result<Vec<OutboxRow>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT rev, ord, seq, segment FROM outbox ORDER BY ord")?;
        let rows = statement.query_map([], |row| {
            Ok(OutboxRow {
                rev: row.get(0)?,
                ord: unsigned(row.get(1)?)?,
                seq: row.get::<_, Option<i64>>(2)?.map(unsigned).transpose()?,
                segment: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
