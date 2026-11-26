//! Join bookkeeping (plan unit M6.3, contract 5.4 schema step 12): the
//! phase and times in `meta`, what the join found at each path it saw
//! first, and the table rows only this replica held. All of it stays as the
//! join's record once it is done.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension};

use super::sql::unsigned;
use super::{Ledger, get_meta, set_meta};
use crate::model::{RelPath, Target};

const PHASE: &str = "join";
const STARTED: &str = "join_started";
const FINISHED: &str = "join_finished";

/// How far a ledger's join is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinPhase {
    /// Started at first contact: paths seen for the first time are noted.
    Running,
    /// A reconcile capture of the whole root finished: the join is done
    /// once the engine is quiet.
    Captured,
    Done,
}

impl JoinPhase {
    const fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Captured => "captured",
            Self::Done => "done",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [Self::Running, Self::Captured, Self::Done]
            .into_iter()
            .find(|phase| phase.name() == text)
    }
}

/// Which side of a path that differed at the join is newer: the one whose
/// version is the winner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Newer {
    /// The joining replica's version.
    Local,
    /// The version the store held.
    Remote,
}

impl Newer {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Remote => "remote",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Local, Self::Remote]
            .into_iter()
            .find(|newer| newer.as_str() == text)
    }
}

/// What a join found at one path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinNote {
    /// The local file held what the store held.
    Adopted,
    /// The store's file was written where none was.
    Installed,
    /// The store knew nothing of it: the local file is published as new.
    Published,
    /// Both held it, differently.
    Differing(Newer),
}

impl JoinNote {
    const fn found(self) -> &'static str {
        match self {
            Self::Adopted => "adopted",
            Self::Installed => "installed",
            Self::Published => "published",
            Self::Differing(_) => "differing",
        }
    }
}

/// What a join found, counted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JoinCounts {
    pub adopted: u64,
    pub installed: u64,
    pub published: u64,
    pub differing: BTreeMap<String, Newer>,
    pub local_rows: u64,
}

impl Ledger {
    pub fn join_phase(&self) -> anyhow::Result<Option<JoinPhase>> {
        let text = get_meta(&self.conn, PHASE)?;
        text.map(|text| {
            JoinPhase::parse(&text)
                .ok_or_else(|| anyhow::anyhow!("the ledger's join phase is unknown: {text:?}"))
        })
        .transpose()
    }

    /// Moves the join to `phase`, recording when it started or finished.
    pub fn set_join_phase(&mut self, phase: JoinPhase, now_ms: i64) -> anyhow::Result<()> {
        let tx = self.write()?;
        set_meta(&tx, PHASE, phase.name())?;
        match phase {
            JoinPhase::Running => set_meta(&tx, STARTED, &now_ms.to_string())?,
            JoinPhase::Captured => {}
            JoinPhase::Done => set_meta(&tx, FINISHED, &now_ms.to_string())?,
        }
        tx.commit()?;
        Ok(())
    }

    /// When the join started and finished, ms since the epoch.
    pub fn join_times(&self) -> anyhow::Result<(Option<i64>, Option<i64>)> {
        let time = |key| -> anyhow::Result<Option<i64>> {
            Ok(get_meta(&self.conn, key)?
                .map(|text| text.parse())
                .transpose()?)
        };
        Ok((time(STARTED)?, time(FINISHED)?))
    }

    /// True when the ledger knows a revision another replica wrote.
    pub fn knows_others(&self) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM revisions WHERE replica <> ?1)",
            [self.replica],
            |row| row.get(0),
        )?)
    }

    /// Records what the join found at `path`, replacing an earlier note,
    /// and the table rows only this replica held, in one transaction.
    pub fn note_join(
        &mut self,
        path: &RelPath,
        note: JoinNote,
        rows: &[Target],
    ) -> anyhow::Result<()> {
        let newer = match note {
            JoinNote::Differing(newer) => Some(newer.as_str()),
            _ => None,
        };
        let tx = self.write()?;
        tx.prepare_cached(
            "INSERT OR REPLACE INTO join_paths (path, found, newer) VALUES (?1, ?2, ?3)",
        )?
        .execute(rusqlite::params![path.as_str(), note.found(), newer])?;
        for row in rows {
            tx.prepare_cached("INSERT OR IGNORE INTO join_rows (target) VALUES (?1)")?
                .execute([row.key()])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Everything the join found so far.
    pub fn join_counts(&self) -> anyhow::Result<JoinCounts> {
        let mut counts = JoinCounts::default();
        let mut statement = self
            .conn
            .prepare("SELECT path, found, newer FROM join_paths ORDER BY path")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?;
        for row in rows {
            let (path, found, newer) = row?;
            match found.as_str() {
                "adopted" => counts.adopted += 1,
                "installed" => counts.installed += 1,
                "published" => counts.published += 1,
                "differing" => {
                    let newer = newer.as_deref().and_then(Newer::parse).ok_or_else(|| {
                        anyhow::anyhow!("the join note of {path} names no newer side")
                    })?;
                    counts.differing.insert(path, newer);
                }
                other => anyhow::bail!("the join note of {path} is unknown: {other:?}"),
            }
        }
        let rows: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM join_rows", [], |row| row.get(0))?;
        counts.local_rows = unsigned(rows)?;
        Ok(counts)
    }
}

/// Inside the commit of a write that created `path` where nothing was:
/// while a join runs, it was installed. A path the join already noted keeps
/// its note.
pub(super) fn note_install_in(conn: &Connection, path: &RelPath) -> anyhow::Result<()> {
    let phase = get_meta(conn, PHASE)?;
    if !matches!(phase.as_deref(), Some("running" | "captured")) {
        return Ok(());
    }
    conn.prepare_cached(
        "INSERT OR IGNORE INTO join_paths (path, found, newer) VALUES (?1, 'installed', NULL)",
    )?
    .execute([path.as_str()])?;
    Ok(())
}

/// True when the journal row of `path` installs a file where none was.
pub(super) fn creates_file(conn: &Connection, path: &RelPath) -> anyhow::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT state = 'prepared' AND prior_size IS NULL FROM applies WHERE path = ?1",
            [path.as_str()],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(false))
}

/// True when the journal row of the document `path` writes it where none
/// was.
pub(super) fn creates_document(conn: &Connection, path: &RelPath) -> anyhow::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT prior_size IS NULL FROM documents WHERE path = ?1",
            [path.as_str()],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(false))
}
