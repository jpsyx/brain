//! Registers (plan contract 5.3): candidates, observed pairs, the shown set,
//! the disk value and the dirty set. Insertion does not depend on delivery
//! order.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::bail;
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::sql::{parse_target, parse_value, value_text};
use super::{Ledger, get_meta, history, set_meta};
use crate::model::{RelPath, ReplicaId, Revision, RevisionId, Target, Value};
use crate::register::Candidate;

/// The meta key holding the newest dirty mark given.
const MARK: &str = "mark";

pub(super) const CANDIDATES: &str = "SELECT c.target, m.rev, m.replica, m.at, m.value
     FROM candidates c JOIN mutations m ON m.target = c.target AND m.rev = c.rev";

impl Ledger {
    /// Adds a revision from any replica. Returns false, changing nothing, when
    /// it is already known.
    pub fn insert_revision(&mut self, revision: &Revision) -> anyhow::Result<bool> {
        let tx = self.write()?;
        let new = insert(&tx, revision)?;
        tx.commit()?;
        Ok(new)
    }

    /// Records a revision this replica just captured: inserts it, makes its
    /// values the disk values and itself the shown set of each target, and
    /// appends it to the outbox. Returns false, changing nothing, when it is
    /// already known. Refuses a revision by another replica, and one with a
    /// mutation that does not observe every revision shown for its target.
    pub fn record_local(&mut self, revision: &Revision) -> anyhow::Result<bool> {
        let replica = self.replica;
        let tx = self.write()?;
        let new = record_local_in(&tx, replica, revision)?;
        tx.commit()?;
        Ok(new)
    }

    /// The target's candidates, sorted by revision id.
    pub fn candidates(&self, target: &Target) -> anyhow::Result<Vec<Candidate>> {
        let mut statement = self
            .conn
            .prepare_cached(&format!("{CANDIDATES} WHERE c.target = ?1 ORDER BY m.rev"))?;
        let rows = statement.query_map([target.key()], read_candidate)?;
        Ok(rows
            .map(|row| row.map(|(_, candidate)| candidate))
            .collect::<Result<_, _>>()?)
    }

    /// Every target's candidates, each list sorted by revision id.
    pub fn all_candidates(&self) -> anyhow::Result<BTreeMap<Target, Vec<Candidate>>> {
        let mut statement = self
            .conn
            .prepare(&format!("{CANDIDATES} ORDER BY c.target, m.rev"))?;
        let mut out: BTreeMap<Target, Vec<Candidate>> = BTreeMap::new();
        for row in statement.query_map([], read_candidate)? {
            let (target, candidate) = row?;
            out.entry(target).or_default().push(candidate);
        }
        Ok(out)
    }

    /// The revisions whose value the disk content of `target` was written from.
    pub fn shown(&self, target: &Target) -> anyhow::Result<BTreeSet<RevisionId>> {
        Ok(shown_in(&self.conn, &target.key())?)
    }

    /// The value last known on disk for `target`.
    pub fn disk(&self, target: &Target) -> anyhow::Result<Option<Value>> {
        let text: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM disk WHERE target = ?1",
                [target.key()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(text.as_deref().map(parse_value).transpose()?)
    }

    /// Every target whose candidates changed since resolve last looked, once
    /// each.
    pub fn dirty(&self) -> anyhow::Result<Vec<Target>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT target FROM dirty ORDER BY target")?;
        let rows = statement.query_map([], |row| parse_target(&row.get::<_, String>(0)?))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The dirty targets marked after `mark`, with the newest mark among
    /// them (`mark` itself when there are none). Each insertion that makes a
    /// target dirty, again or for the first time, gives it a newer mark.
    pub fn dirty_since(&self, mark: i64) -> anyhow::Result<(Vec<Target>, i64)> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT target, mark FROM dirty WHERE mark > ?1 ORDER BY mark")?;
        let rows = statement.query_map([mark], |row| {
            Ok((
                parse_target(&row.get::<_, String>(0)?)?,
                row.get::<_, i64>(1)?,
            ))
        })?;
        let mut targets = Vec::new();
        let mut newest = mark;
        for row in rows {
            let (target, at) = row?;
            targets.push(target);
            newest = newest.max(at);
        }
        Ok((targets, newest))
    }
}

pub(super) fn shown_in(conn: &Connection, key: &str) -> rusqlite::Result<BTreeSet<RevisionId>> {
    let mut statement = conn.prepare_cached("SELECT rev FROM shown WHERE target = ?1")?;
    let rows = statement.query_map([key], |row| row.get(0))?;
    rows.collect()
}

/// The algorithm of contract 5.3, inside the caller's transaction.
pub(super) fn insert(conn: &Connection, revision: &Revision) -> anyhow::Result<bool> {
    if !history::record(conn, revision)? {
        return Ok(false);
    }
    let mark = next_mark(conn)?;
    for mutation in &revision.mutations {
        let key = mutation.target.key();
        let doc = doc(&mutation.target);
        for observed in &mutation.observed {
            conn.prepare_cached("INSERT OR IGNORE INTO observed (target, rev) VALUES (?1, ?2)")?
                .execute(params![key, observed])?;
            conn.prepare_cached("DELETE FROM candidates WHERE target = ?1 AND rev = ?2")?
                .execute(params![key, observed])?;
        }
        conn.prepare_cached(
            "INSERT INTO candidates (target, rev, doc)
             SELECT ?1, ?2, ?3
             WHERE NOT EXISTS (SELECT 1 FROM observed WHERE target = ?1 AND rev = ?2)",
        )?
        .execute(params![key, revision.id, doc])?;
        conn.prepare_cached(
            "INSERT INTO dirty (target, doc, mark) VALUES (?1, ?2, ?3)
             ON CONFLICT (target) DO UPDATE SET mark = excluded.mark",
        )?
        .execute(params![key, doc, mark])?;
    }
    Ok(true)
}

/// A mark newer than every mark given so far, inside the caller's
/// transaction.
pub(super) fn next_mark(conn: &Connection) -> anyhow::Result<i64> {
    let mark = get_meta(conn, MARK)?
        .unwrap_or_default()
        .parse::<i64>()
        .unwrap_or(0)
        + 1;
    set_meta(conn, MARK, &mark.to_string())?;
    Ok(mark)
}

fn doc(target: &Target) -> Option<&str> {
    target.doc().map(RelPath::as_str)
}

pub(super) fn read_candidate(row: &Row<'_>) -> rusqlite::Result<(Target, Candidate)> {
    let target = parse_target(&row.get::<_, String>(0)?)?;
    let candidate = Candidate {
        rev: row.get(1)?,
        replica: row.get(2)?,
        at: row.get(3)?,
        value: parse_value(&row.get::<_, String>(4)?)?,
    };
    Ok((target, candidate))
}

/// [`Ledger::record_local`] inside the caller's transaction.
pub(super) fn record_local_in(
    conn: &Connection,
    replica: ReplicaId,
    revision: &Revision,
) -> anyhow::Result<bool> {
    if revision.replica != replica {
        bail!(
            "revision {} is by replica {}, not this ledger's {replica}",
            revision.id,
            revision.replica,
        );
    }
    for mutation in &revision.mutations {
        let shown = shown_in(conn, &mutation.target.key())?;
        if !shown.is_subset(&mutation.observed) {
            bail!(
                "revision {} does not observe everything shown for {}",
                revision.id,
                mutation.target.key()
            );
        }
    }
    if !insert(conn, revision)? {
        return Ok(false);
    }
    for mutation in &revision.mutations {
        let key = mutation.target.key();
        conn.execute(
            "INSERT OR REPLACE INTO disk (target, doc, value) VALUES (?1, ?2, ?3)",
            params![key, doc(&mutation.target), value_text(&mutation.value)?],
        )?;
        conn.execute("DELETE FROM shown WHERE target = ?1", [&key])?;
        conn.execute(
            "INSERT INTO shown (target, rev) VALUES (?1, ?2)",
            params![key, revision.id],
        )?;
    }
    append_outbox(conn, revision.id)?;
    Ok(true)
}

/// Appends a local revision to the outbox, inside the caller's transaction.
pub(super) fn append_outbox(conn: &Connection, rev: RevisionId) -> anyhow::Result<()> {
    let ord: u64 = get_meta(conn, "next_ord")?.unwrap_or_default().parse()?;
    conn.execute(
        "INSERT INTO outbox (rev, ord) VALUES (?1, ?2)",
        params![rev, super::sql::signed(ord)?],
    )?;
    set_meta(conn, "next_ord", &(ord + 1).to_string())?;
    Ok(())
}
