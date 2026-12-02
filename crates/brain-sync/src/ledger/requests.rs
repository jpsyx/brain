//! The runner's durable requests and the record of its attempts (plan unit
//! M4.2, contract 5.4). Clients insert request rows; the runner reads the
//! rows newer than the last one it saw and marks them done or failed.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::connect;

/// The `outcome` of a request a pass served.
pub const DONE: &str = "done";
/// The `outcome` of a failed attempt.
pub const FAILED: &str = "failed";
/// `attempts` keeps this many of its newest rows.
const KEEP_ATTEMPTS: i64 = 200;

/// A connection to the ledger for the runner's tables.
///
/// The tables are `requests`, `attempts`, `status`, `transfers` and
/// `frontends`. Opening one applies the schema steps but binds no identity,
/// so a client can use it before any engine has opened the ledger.
pub struct Board {
    pub(super) conn: Connection,
}

/// One durable request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestRow {
    pub id: i64,
    pub kind: String,
    /// JSON: `{"paths":[...],"confirm_deletes":false,"target":null,"revision":null,"winner":null,"losers":null,"field_candidates":null,"runner":null}`.
    pub args: String,
    /// When it was made, ms since the epoch.
    pub created: i64,
    /// When it was served. `None` while it waits.
    pub done: Option<i64>,
    /// [`DONE`] once served; otherwise the error of the last attempt that
    /// covered it, if one failed.
    pub outcome: Option<String>,
    /// JSON `PassCounts` of the pass that served it (M5.7). `None` for a
    /// request served between steps or after a later recheck.
    pub counts: Option<String>,
}

/// One pass, poll, mid-pass publish, or failed step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttemptRow {
    pub id: i64,
    pub started: i64,
    pub finished: Option<i64>,
    /// What the runner was doing: `pass`, `poll`, `publish`, or the phase a
    /// failed step was in.
    pub phase: String,
    /// [`DONE`] or [`FAILED`].
    pub outcome: Option<String>,
    /// JSON [`super::status::AttemptDetail`] for a finished attempt, or the
    /// error of a failed attempt.
    pub detail: Option<String>,
}

impl AttemptRow {
    /// Parses `detail` as [`super::status::AttemptDetail`] when the attempt
    /// ended [`DONE`].
    #[must_use]
    pub fn detail_counts(&self) -> Option<super::status::AttemptDetail> {
        if self.outcome.as_deref() != Some(DONE) {
            return None;
        }
        self.detail
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok())
    }
}

impl Board {
    /// Opens or creates `<state_dir>/ledger.db` with every schema step.
    pub fn open(state_dir: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            conn: connect(state_dir)?,
        })
    }

    /// Inserts one request row and returns its id.
    pub fn insert_request(&self, kind: &str, args: &str, created: i64) -> anyhow::Result<i64> {
        self.conn.execute(
            "INSERT INTO requests (kind, args, created) VALUES (?1, ?2, ?3)",
            params![kind, args, created],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn request(&self, id: i64) -> anyhow::Result<Option<RequestRow>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, kind, args, created, done, outcome, counts FROM requests WHERE id = ?1",
                [id],
                request_row,
            )
            .optional()?)
    }

    /// Requests newer than `after` that are not done, oldest first.
    pub fn open_requests(&self, after: i64) -> anyhow::Result<Vec<RequestRow>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, kind, args, created, done, outcome, counts FROM requests
             WHERE id > ?1 AND done IS NULL ORDER BY id",
        )?;
        let rows = statement.query_map([after], request_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// True when a request newer than `after` is not done.
    pub fn has_open_requests(&self, after: i64) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM requests WHERE id > ?1 AND done IS NULL)",
            [after],
            |row| row.get(0),
        )?)
    }

    /// Marks `ids` done at `at` with `outcome`, in one transaction.
    pub fn finish_requests(&mut self, ids: &[i64], at: i64, outcome: &str) -> anyhow::Result<()> {
        let tx = self.conn.transaction()?;
        for id in ids {
            tx.execute(
                "UPDATE requests SET done = ?2, outcome = ?3 WHERE id = ?1",
                params![id, at, outcome],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Marks `ids` served by a pass at `at`, with the pass's `counts` (JSON
    /// `PassCounts`), in one transaction.
    pub fn finish_served(&mut self, ids: &[i64], at: i64, counts: &str) -> anyhow::Result<()> {
        let tx = self.conn.transaction()?;
        for id in ids {
            tx.execute(
                "UPDATE requests SET done = ?2, outcome = ?3, counts = ?4 WHERE id = ?1",
                params![id, at, DONE, counts],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Records `error` on each of `ids` that is not done. They stay open.
    pub fn fail_requests(&mut self, ids: &[i64], error: &str) -> anyhow::Result<()> {
        let tx = self.conn.transaction()?;
        for id in ids {
            tx.execute(
                "UPDATE requests SET outcome = ?2 WHERE id = ?1 AND done IS NULL",
                params![id, error],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Deletes the requests done before `before`.
    pub fn prune_requests(&self, before: i64) -> anyhow::Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM requests WHERE done IS NOT NULL AND done < ?1",
            [before],
        )?)
    }

    /// Appends an attempt and drops all but the newest [`KEEP_ATTEMPTS`].
    pub fn record_attempt(
        &mut self,
        started: i64,
        finished: i64,
        phase: &str,
        outcome: &str,
        detail: Option<&str>,
    ) -> anyhow::Result<()> {
        let tx = self.conn.transaction()?;
        tx.prepare_cached(
            "INSERT INTO attempts (started, finished, phase, outcome, detail)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?
        .execute(params![started, finished, phase, outcome, detail])?;
        tx.prepare_cached(
            "DELETE FROM attempts WHERE id <= (SELECT MAX(id) FROM attempts) - ?1",
        )?
        .execute([KEEP_ATTEMPTS])?;
        tx.commit()?;
        Ok(())
    }

    /// Every kept attempt, oldest first.
    pub fn attempts(&self) -> anyhow::Result<Vec<AttemptRow>> {
        read_attempts_from(&self.conn)
    }
}

pub(super) fn read_attempts_from(conn: &Connection) -> anyhow::Result<Vec<AttemptRow>> {
    let mut statement = conn.prepare_cached(
        "SELECT id, started, finished, phase, outcome, detail FROM attempts ORDER BY id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(AttemptRow {
            id: row.get(0)?,
            started: row.get(1)?,
            finished: row.get(2)?,
            phase: row.get(3)?,
            outcome: row.get(4)?,
            detail: row.get(5)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn request_row(row: &Row<'_>) -> rusqlite::Result<RequestRow> {
    Ok(RequestRow {
        id: row.get(0)?,
        kind: row.get(1)?,
        args: row.get(2)?,
        created: row.get(3)?,
        done: row.get(4)?,
        outcome: row.get(5)?,
        counts: row.get(6)?,
    })
}
