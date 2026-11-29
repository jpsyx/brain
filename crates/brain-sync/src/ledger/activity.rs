//! What the runner reports and who keeps it alive (plan unit M4.2, contract
//! 5.4): the `status` key-value rows, the running `transfers`, and one
//! `frontends` heartbeat per process.

use std::collections::BTreeMap;

use rusqlite::{Connection, params};

use super::Board;
use super::sql::{signed, unsigned};
use crate::engine::TransferProgress;

impl Board {
    /// Writes the runner's report in one transaction: each status key with a
    /// value is set and each with `None` removed, and, when `transfers` is
    /// given, the transfers rows are replaced by it, stamped `at`.
    pub fn report(
        &mut self,
        values: &[(&str, Option<String>)],
        transfers: Option<&[TransferProgress]>,
        at: i64,
    ) -> anyhow::Result<()> {
        let tx = self.conn.transaction()?;
        for (key, value) in values {
            match value {
                Some(value) => tx.execute(
                    "INSERT OR REPLACE INTO status (key, value) VALUES (?1, ?2)",
                    [key, value.as_str()],
                )?,
                None => tx.execute("DELETE FROM status WHERE key = ?1", [key])?,
            };
        }
        if let Some(transfers) = transfers {
            replace_transfers(&tx, transfers, at)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Every status key and its value.
    pub fn status_values(&self) -> anyhow::Result<BTreeMap<String, String>> {
        status_values(&self.conn)
    }

    /// The transfers the runner last reported, in job order.
    pub fn transfers(&self) -> anyhow::Result<Vec<TransferProgress>> {
        transfers(&self.conn)
    }

    /// Records that process `pid` was alive at `at`.
    pub fn heartbeat(&self, pid: u32, at: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO frontends (pid, heartbeat) VALUES (?1, ?2)",
            params![pid, at],
        )?;
        Ok(())
    }

    pub fn remove_frontend(&self, pid: u32) -> anyhow::Result<()> {
        self.conn
            .execute("DELETE FROM frontends WHERE pid = ?1", [pid])?;
        Ok(())
    }

    /// The frontends whose last heartbeat is at `since` or later.
    pub fn live_frontends(&self, since: i64) -> anyhow::Result<usize> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT COUNT(*) FROM frontends WHERE heartbeat >= ?1")?;
        let count: i64 = statement.query_row([since], |row| row.get(0))?;
        Ok(usize::try_from(count)?)
    }
}

/// Every status key and its value on `conn`.
pub(super) fn status_values(conn: &Connection) -> anyhow::Result<BTreeMap<String, String>> {
    let mut statement = conn.prepare_cached("SELECT key, value FROM status")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The transfers on `conn`, in job order.
pub(super) fn transfers(conn: &Connection) -> anyhow::Result<Vec<TransferProgress>> {
    let mut statement =
        conn.prepare_cached("SELECT direction, label, bytes, total FROM transfers ORDER BY job")?;
    let rows = statement.query_map([], |row| {
        Ok(TransferProgress {
            upload: row.get::<_, String>(0)? == "up",
            label: row.get(1)?,
            bytes: unsigned(row.get(2)?)?,
            total: row.get::<_, Option<i64>>(3)?.map(unsigned).transpose()?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn replace_transfers(
    tx: &rusqlite::Transaction<'_>,
    transfers: &[TransferProgress],
    at: i64,
) -> anyhow::Result<()> {
    tx.execute("DELETE FROM transfers", [])?;
    for (job, transfer) in (1_i64..).zip(transfers) {
        tx.execute(
            "INSERT INTO transfers (job, direction, label, bytes, total, updated)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                job,
                if transfer.upload { "up" } else { "down" },
                transfer.label,
                signed(transfer.bytes)?,
                transfer.total.map(signed).transpose()?,
                at,
            ],
        )?;
    }
    Ok(())
}
