//! The disk side of the registers (plan contract 5.3): adoption, resolve and
//! materialize updates, and what capture reads before it decides.

use rusqlite::{Connection, OptionalExtension, params};

use super::entries::{self, Entry};
use super::sql::{parse_target, parse_value, value_text};
use super::{Ledger, get_meta, set_meta};
use crate::model::{RelPath, RevisionId, Target, Value};

/// The meta key recording that the first discover cycle completed (C16).
const CONTACTED: &str = "contacted";
/// The meta key holding the fingerprint of the capture policy last opened.
const POLICY: &str = "policy";

impl Ledger {
    /// True once the first discover cycle of this ledger's life completed.
    pub fn contacted(&self) -> anyhow::Result<bool> {
        Ok(get_meta(&self.conn, CONTACTED)?.is_some())
    }

    pub fn set_contacted(&mut self) -> anyhow::Result<()> {
        set_meta(&self.conn, CONTACTED, "1")?;
        Ok(())
    }

    /// The newest edit time among the mutations shown for `target`.
    pub fn newest_shown_at(&self, target: &Target) -> anyhow::Result<Option<i64>> {
        Ok(self.conn.query_row(
            "SELECT MAX(m.at) FROM shown s
             JOIN mutations m ON m.target = s.target AND m.rev = s.rev
             WHERE s.target = ?1",
            [target.key()],
            |row| row.get(0),
        )?)
    }

    /// The modification time a file mutation carries.
    pub fn mutation_mtime(&self, target: &Target, rev: RevisionId) -> anyhow::Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT mtime_ms FROM mutations WHERE target = ?1 AND rev = ?2",
                params![target.key(), rev],
                |row| row.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Every file whose last known disk value is not `Deleted`, sorted.
    pub fn disk_files(&self) -> anyhow::Result<Vec<RelPath>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT target, value FROM disk WHERE doc IS NULL ORDER BY target")?;
        let rows = statement.query_map([], |row| {
            Ok((
                parse_target(&row.get::<_, String>(0)?)?,
                parse_value(&row.get::<_, String>(1)?)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            if let (Target::File(path), value) = row? {
                if value != Value::Deleted {
                    out.push(path);
                }
            }
        }
        Ok(out)
    }

    /// Every file and document below the directory `dir` whose last known
    /// disk value is not `Deleted`, sorted (M4.2: a hinted directory, or a
    /// hinted path that is gone).
    pub fn disk_below(&self, dir: &RelPath) -> anyhow::Result<Vec<RelPath>> {
        let deleted = value_text(&Value::Deleted)?;
        // JSON escapes each character on its own, so the key of every file
        // below `dir/` starts with the key of `dir/x` cut before `x"}`.
        let probe = Target::File(RelPath::new(&format!("{dir}/x"))?).key();
        let low = &probe[..probe.len() - 3];
        let high = format!("{}0", &low[..low.len() - 1]);
        let mut out = std::collections::BTreeSet::new();
        let mut files = self.conn.prepare_cached(
            "SELECT target FROM disk
             WHERE doc IS NULL AND target >= ?1 AND target < ?2 AND value <> ?3",
        )?;
        for target in files.query_map(params![low, high, deleted], |row| {
            parse_target(&row.get::<_, String>(0)?)
        })? {
            if let Target::File(path) = target? {
                out.insert(path);
            }
        }
        let mut docs = self.conn.prepare_cached(
            "SELECT DISTINCT doc FROM disk WHERE doc >= ?1 AND doc < ?2 AND value <> ?3",
        )?;
        for doc in docs.query_map(
            params![format!("{dir}/"), format!("{dir}0"), deleted],
            |row| row.get::<_, String>(0),
        )? {
            out.insert(RelPath::new(&doc?)?);
        }
        Ok(out.into_iter().collect())
    }

    /// Adoption: capture found the current winner's value on disk. `disk` is
    /// the value, `shown` every candidate with it, and the path's entry is
    /// `entry`, in one transaction.
    pub fn adopt_file(
        &mut self,
        path: &RelPath,
        value: &Value,
        entry: Option<&Entry>,
    ) -> anyhow::Result<()> {
        let target = Target::File(path.clone());
        let tx = self.write()?;
        set_entry(&tx, path, entry)?;
        set_disk(&tx, &target, value)?;
        tx.execute("DELETE FROM shown WHERE target = ?1", [target.key()])?;
        show_matching(&tx, &target, value)?;
        tx.commit()?;
        Ok(())
    }

    /// Resolve found the winner's value already on disk: `shown` gains every
    /// candidate with that value and the target is no longer dirty.
    pub fn show(&mut self, target: &Target, value: &Value) -> anyhow::Result<()> {
        let tx = self.write()?;
        show_matching(&tx, target, value)?;
        tx.execute("DELETE FROM dirty WHERE target = ?1", [target.key()])?;
        tx.commit()?;
        Ok(())
    }

    /// Records the capture policy's fingerprint. When it differs from the
    /// stored one, every target with a candidate is dirty again, in the same
    /// transaction: resolve cleared the ones the old policy skipped without
    /// writing them. Returns true when it differed.
    pub fn set_policy(&mut self, fingerprint: &str) -> anyhow::Result<bool> {
        let tx = self.write()?;
        if get_meta(&tx, POLICY)?.as_deref() == Some(fingerprint) {
            return Ok(false);
        }
        let mark = super::registers::next_mark(&tx)?;
        tx.execute(
            "INSERT INTO dirty (target, doc, mark)
             SELECT DISTINCT target, doc, ?1 FROM candidates WHERE true
             ON CONFLICT (target) DO UPDATE SET mark = excluded.mark",
            [mark],
        )?;
        set_meta(&tx, POLICY, fingerprint)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn clear_dirty(&mut self, target: &Target) -> anyhow::Result<()> {
        self.conn
            .execute("DELETE FROM dirty WHERE target = ?1", [target.key()])?;
        Ok(())
    }
}

/// Materialize wrote `value` at `path` (contract 5.3): the path's entry,
/// `disk` the value, and `shown` every candidate except `unseen`, inside the
/// caller's transaction. The target stays dirty when `unseen` is set: that
/// candidate was never on disk and may be the winner.
pub(super) fn materialize_in(
    conn: &Connection,
    path: &RelPath,
    value: &Value,
    entry: Option<&Entry>,
    unseen: Option<RevisionId>,
) -> anyhow::Result<()> {
    let target = Target::File(path.clone());
    let key = target.key();
    set_entry(conn, path, entry)?;
    set_disk(conn, &target, value)?;
    conn.execute("DELETE FROM shown WHERE target = ?1", [&key])?;
    conn.execute(
        "INSERT INTO shown (target, rev) SELECT target, rev FROM candidates
         WHERE target = ?1 AND (?2 IS NULL OR rev <> ?2)",
        params![key, unseen],
    )?;
    if unseen.is_none() {
        conn.execute("DELETE FROM dirty WHERE target = ?1", [&key])?;
    }
    Ok(())
}

pub(super) fn set_entry(
    conn: &Connection,
    path: &RelPath,
    entry: Option<&Entry>,
) -> anyhow::Result<()> {
    entry.map_or_else(
        || entries::remove(conn, path),
        |entry| entries::put(conn, path, entry),
    )
}

pub(super) fn set_disk(conn: &Connection, target: &Target, value: &Value) -> anyhow::Result<()> {
    conn.prepare_cached("INSERT OR REPLACE INTO disk (target, doc, value) VALUES (?1, ?2, ?3)")?
        .execute(params![
            target.key(),
            target.doc().map(RelPath::as_str),
            value_text(value)?
        ])?;
    Ok(())
}

/// Adds every candidate of `target` whose value is `value` to its shown set.
pub(super) fn show_matching(
    conn: &Connection,
    target: &Target,
    value: &Value,
) -> anyhow::Result<()> {
    conn.prepare_cached(
        "INSERT OR IGNORE INTO shown (target, rev)
         SELECT c.target, c.rev FROM candidates c
         JOIN mutations m ON m.target = c.target AND m.rev = c.rev
         WHERE c.target = ?1 AND m.value = ?2",
    )?
    .execute(params![target.key(), value_text(value)?])?;
    Ok(())
}
