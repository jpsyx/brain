//! The apply journal (plan contract 5.4, unit M2.4): one row per file
//! replacement in flight, committed before the swap, so that a restart can
//! tell whether the swap happened.

use std::path::PathBuf;

use anyhow::Context;
use rusqlite::{OptionalExtension, params};

use super::Ledger;
use super::local::materialize_in;
use super::registers::record_local_in;
use super::sql::{parse_value, signed, unsigned};
use crate::ledger::Entry;
use crate::model::{RelPath, Revision, RevisionId, Target, Value};

/// What an apply journal row is moving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyState {
    /// A blob install: `install` is the prepared file, `inode` its inode.
    /// After the swap `install` holds the displaced file, if there was one.
    Prepared,
    /// A deletion: `install` is where the target is moved aside, `inode` the
    /// target's inode.
    Removing,
}

impl ApplyState {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Prepared => "prepared",
            Self::Removing => "removing",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "prepared" => Some(Self::Prepared),
            "removing" => Some(Self::Removing),
            _ => None,
        }
    }
}

/// One file replacement in flight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Apply {
    pub path: RelPath,
    /// The revision whose value is being written.
    pub rev: RevisionId,
    /// A file in the staging directory: see [`ApplyState`].
    pub install: PathBuf,
    pub inode: u64,
    pub state: ApplyState,
    /// When the row was written, ms since the epoch.
    pub started: i64,
    /// The path's entry when the install revalidated it (step 2): what a
    /// displaced file must match to not be an edit. `None`: it was absent.
    pub prior: Option<Entry>,
}

impl Ledger {
    /// Journals one replacement before its swap: [`Ledger::begin_applies`]
    /// of one.
    pub fn begin_apply(&mut self, apply: &Apply) -> anyhow::Result<()> {
        self.begin_applies(&[apply])?
            .pop()
            .context("journaling one replacement gave no result")?
    }

    /// Journals a group of replacements before their swaps, in one durable
    /// transaction: a row a power cut undid after its swap reached the disk
    /// would leave the displaced file unnamed (final review I3), and one
    /// flush for the group costs what one install flush costs. Each row gets
    /// its own result, in order: a row already there for a path is that
    /// row's error (it must be recovered first) and the others still go in.
    ///
    /// # Errors
    ///
    /// When the transaction itself fails; then no row went in.
    pub fn begin_applies(&mut self, applies: &[&Apply]) -> anyhow::Result<Vec<anyhow::Result<()>>> {
        self.durably(|tx| {
            Ok(applies
                .iter()
                .map(|apply| insert_apply(tx, apply))
                .collect())
        })
    }

    /// Every journaled replacement, by path.
    pub fn applies(&self) -> anyhow::Result<Vec<Apply>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT path, rev, install, inode, state, started,
               prior_size, prior_mtime_ns, prior_inode, prior_sha256
             FROM applies ORDER BY path",
        )?;
        let rows = statement.query_map([], |row| {
            let prior = match (row.get(6)?, row.get(7)?, row.get(8)?, row.get(9)?) {
                (Some(size), Some(mtime_ns), Some(inode), Some(sha256)) => Some(Entry {
                    size: unsigned(size)?,
                    mtime_ns,
                    inode: unsigned(inode)?,
                    sha256,
                }),
                _ => None,
            };
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, RevisionId>(1)?,
                row.get::<_, String>(2)?,
                unsigned(row.get(3)?)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
                prior,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (path, rev, install, inode, state, started, prior) = row?;
            out.push(Apply {
                path: RelPath::new(&path)?,
                rev,
                install: PathBuf::from(install),
                inode,
                state: ApplyState::parse(&state)
                    .with_context(|| format!("the apply journal has an unknown state {state:?}"))?,
                started,
                prior,
            });
        }
        Ok(out)
    }

    /// Removes the journal row of `path`: its swap did not happen.
    pub fn drop_apply(&mut self, path: &RelPath) -> anyhow::Result<()> {
        self.conn
            .execute("DELETE FROM applies WHERE path = ?1", [path.as_str()])?;
        Ok(())
    }

    /// Materialize wrote `value` at `path` (step 7 of the install): a
    /// `displaced` edit recorded as a local revision, the path's entry,
    /// `disk` the value, `shown` every candidate but the displaced edit, the
    /// journal row gone, and the target clean unless an edit was displaced,
    /// in one transaction. A file created where none was is a join's install
    /// (M6.3).
    pub fn finish_apply(
        &mut self,
        path: &RelPath,
        value: &Value,
        entry: Option<&Entry>,
        displaced: Option<&Revision>,
    ) -> anyhow::Result<()> {
        let replica = self.replica;
        let tx = self.write()?;
        if let Some(revision) = displaced {
            record_local_in(&tx, replica, revision)?;
        }
        if super::join::creates_file(&tx, path)? {
            super::join::note_install_in(&tx, path)?;
        }
        materialize_in(
            &tx,
            path,
            value,
            entry,
            displaced.map(|revision| revision.id),
        )?;
        tx.execute("DELETE FROM applies WHERE path = ?1", [path.as_str()])?;
        tx.commit()?;
        Ok(())
    }

    /// The value a revision wrote to a file, and the modification time the
    /// file gets: its `mtime_ms`, or its `at` when it has none.
    pub fn mutation_file(
        &self,
        path: &RelPath,
        rev: RevisionId,
    ) -> anyhow::Result<Option<(Value, i64)>> {
        let row: Option<(String, i64)> = self
            .conn
            .query_row(
                "SELECT value, COALESCE(mtime_ms, at) FROM mutations WHERE target = ?1 AND rev = ?2",
                params![Target::File(path.clone()).key(), rev],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        row.map(|(value, mtime)| Ok((parse_value(&value)?, mtime)))
            .transpose()
    }
}

/// One `applies` row. A failed insert undoes only itself, so the rest of a
/// group's transaction stands.
fn insert_apply(tx: &rusqlite::Transaction<'_>, apply: &Apply) -> anyhow::Result<()> {
    let install = apply
        .install
        .to_str()
        .context("the install path is not UTF-8")?;
    let prior = apply.prior.as_ref();
    tx.execute(
        "INSERT INTO applies (path, rev, install, inode, state, started,
           prior_size, prior_mtime_ns, prior_inode, prior_sha256)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            apply.path.as_str(),
            apply.rev,
            install,
            signed(apply.inode)?,
            apply.state.as_str(),
            apply.started,
            prior.map(|entry| signed(entry.size)).transpose()?,
            prior.map(|entry| entry.mtime_ns),
            prior.map(|entry| signed(entry.inode)).transpose()?,
            prior.map(|entry| entry.sha256),
        ],
    )
    .with_context(|| format!("journaling the install of {}", apply.path))?;
    Ok(())
}
