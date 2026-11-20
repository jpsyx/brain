//! Problems the engine could not resolve on its own, one row per path and
//! kind (plan contract 5.4, unit M2.1). A path is a workspace-relative path,
//! `.` for the workspace as a whole, or `<stream>:<seq>` for a revision.

use std::collections::BTreeMap;
use std::fmt;

use rusqlite::{Connection, params};

use super::Ledger;

/// What kind of problem a pending row reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PendingKind {
    /// Opening or reading failed.
    Unreadable,
    /// The file changed while it was read. It is read again on the next pass.
    Changing,
    /// A symbolic link, a special file, a name that is not UTF-8, a name that
    /// differs from another only by case, or something in a winner's way.
    Unsupported,
    InvalidTable,
    MissingObject,
    NoExchange,
    Protected,
    UnreadableRevision,
    DeleteGuard,
}

const KINDS: [(PendingKind, &str); 9] = [
    (PendingKind::Unreadable, "unreadable"),
    (PendingKind::Changing, "changing"),
    (PendingKind::Unsupported, "unsupported"),
    (PendingKind::InvalidTable, "invalid_table"),
    (PendingKind::MissingObject, "missing_object"),
    (PendingKind::NoExchange, "no_exchange"),
    (PendingKind::Protected, "protected"),
    (PendingKind::UnreadableRevision, "unreadable_revision"),
    (PendingKind::DeleteGuard, "delete_guard"),
];

impl PendingKind {
    /// The name stored in the ledger.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        KINDS
            .iter()
            .find(|(kind, _)| *kind == self)
            .map_or("unknown", |(_, name)| name)
    }

    /// The kind a stored name stands for.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        KINDS
            .iter()
            .find(|(_, known)| *known == name)
            .map(|(kind, _)| *kind)
    }
}

impl fmt::Display for PendingKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One reported problem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingRow {
    pub path: String,
    pub kind: PendingKind,
    pub detail: String,
    /// When the problem was first reported, ms since the epoch.
    pub since: i64,
}

/// Problems found in one pass, by path and kind, with their detail.
pub type Problems = BTreeMap<(String, PendingKind), String>;

impl Ledger {
    /// Every pending row, by path and kind.
    pub fn pending(&self) -> anyhow::Result<Vec<PendingRow>> {
        read_pending(&self.conn)
    }

    /// The kinds of row `path` has.
    pub fn pending_at(&self, path: &str) -> anyhow::Result<Vec<PendingKind>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT kind FROM pending WHERE path = ?1")?;
        let rows = statement.query_map([path], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.extend(PendingKind::parse(&row?));
        }
        Ok(out)
    }

    /// Records a problem. A row already there keeps its `since`.
    pub fn set_pending(
        &mut self,
        path: &str,
        kind: PendingKind,
        detail: &str,
        now: i64,
    ) -> anyhow::Result<()> {
        upsert(&self.conn, path, kind, detail, now)
    }

    /// Removes the rows of `path` with any of `kinds`.
    pub fn clear_pending(&mut self, path: &str, kinds: &[PendingKind]) -> anyhow::Result<()> {
        for kind in kinds {
            self.conn
                .prepare_cached("DELETE FROM pending WHERE path = ?1 AND kind = ?2")?
                .execute(params![path, kind.as_str()])?;
        }
        Ok(())
    }

    /// After a full pass: the rows of `kinds` are exactly `found`, except the
    /// row for `.`, which the pass does not own. Rows that stay keep their
    /// `since`.
    pub fn replace_pending(
        &mut self,
        kinds: &[PendingKind],
        found: &Problems,
        now: i64,
    ) -> anyhow::Result<()> {
        let tx = self.write()?;
        let mut stale = Vec::new();
        {
            let mut statement = tx.prepare("SELECT path, kind FROM pending WHERE path <> '.'")?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (path, name) = row?;
                if let Some(kind) = PendingKind::parse(&name).filter(|kind| kinds.contains(kind)) {
                    if !found.contains_key(&(path.clone(), kind)) {
                        stale.push((path, name));
                    }
                }
            }
        }
        for (path, name) in stale {
            tx.execute(
                "DELETE FROM pending WHERE path = ?1 AND kind = ?2",
                params![path, name],
            )?;
        }
        for ((path, kind), detail) in found {
            upsert(&tx, path, *kind, detail, now)?;
        }
        tx.commit()?;
        Ok(())
    }
}

pub(super) fn upsert(
    conn: &Connection,
    path: &str,
    kind: PendingKind,
    detail: &str,
    now: i64,
) -> anyhow::Result<()> {
    conn.prepare_cached(
        "INSERT INTO pending (path, kind, detail, since) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (path, kind) DO UPDATE SET detail = excluded.detail",
    )?
    .execute(params![path, kind.as_str(), detail, now])?;
    Ok(())
}

/// Every pending row on `conn`, by path and kind. The status model reads
/// them through a read-only connection.
pub(super) fn read_pending(conn: &Connection) -> anyhow::Result<Vec<PendingRow>> {
    let mut statement =
        conn.prepare_cached("SELECT path, kind, detail, since FROM pending ORDER BY path, kind")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (path, kind, detail, since) = row?;
        let kind = PendingKind::parse(&kind)
            .ok_or_else(|| anyhow::anyhow!("the ledger has an unknown pending kind {kind:?}"))?;
        out.push(PendingRow {
            path,
            kind,
            detail,
            since,
        });
    }
    out.sort_by(|a, b| (&a.path, a.kind).cmp(&(&b.path, b.kind)));
    Ok(out)
}
