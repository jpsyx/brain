//! The local ledger (design 4.3, plan contract 5.4).
//!
//! One SQLite database per workspace per machine, never synced. Every write
//! is one short transaction. Nothing here touches the network or reads a
//! workspace file.

mod activity;
mod applies;
mod blobs;
mod choices;
mod cursors;
mod discover;
mod documents;
mod entries;
mod genesis;
mod history;
mod join;
mod leases;
mod local;
mod outbox;
mod pending;
mod publish;
mod registers;
pub(crate) mod requests;
mod schema;
mod sql;
pub(crate) mod status;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, bail};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};

use crate::model::{ReplicaId, StreamId, WorkspaceId};

pub use applies::{Apply, ApplyState};
pub use blobs::Blob;
pub use cursors::Cursor;
pub use discover::SegmentInsert;
pub use documents::{DocumentWrite, Prior};
pub use entries::Entry;
pub use genesis::{GenesisPhase, LegacyObject, Route};
pub use join::{JoinCounts, JoinNote, JoinPhase, Newer};
pub use outbox::OutboxRow;
pub use pending::{PendingKind, PendingRow, Problems};
pub use publish::{OwnSegment, Placement};
pub use requests::{AttemptRow, Board, RequestRow};
pub use status::{AttemptDetail, Phase, Status};

/// The database file inside the state directory.
pub const FILE: &str = "ledger.db";

/// An open ledger and the identity it writes under.
pub struct Ledger {
    conn: Connection,
    workspace: WorkspaceId,
    replica: ReplicaId,
    stream: StreamId,
    /// How many [`Ledger::durably`] commits this connection made.
    durable_commits: u64,
    /// How many blob rows this connection turned from not remote to remote.
    newly_remote: u64,
    /// Whether [`Ledger::durably`] asks SQLite for `F_FULLFSYNC`: always,
    /// unless the `BRAIN_TEST_PLAIN_FSYNC` test switch is set.
    full_fsync: bool,
}

impl Ledger {
    /// Opens or creates `<state_dir>/ledger.db` for `workspace` on the machine
    /// whose hardware ID is `hardware`.
    ///
    /// A new ledger mints a replica and a stream. A ledger of another workspace
    /// is refused. A different hardware ID means the state directory was
    /// cloned to another machine: a new replica and stream are minted and the
    /// unpublished outbox is kept to be placed again under the new stream.
    pub fn open(state_dir: &Path, workspace: WorkspaceId, hardware: &str) -> anyhow::Result<Self> {
        let mut conn = connect(state_dir)?;
        let (replica, stream) = bind(&mut conn, workspace, hardware)?;
        Ok(Self {
            conn,
            workspace,
            replica,
            stream,
            durable_commits: 0,
            newly_remote: 0,
            full_fsync: !crate::durable::plain_fsync(),
        })
    }

    /// Opens `<state_dir>/ledger.db` read-only, binding nothing and creating
    /// nothing (M5.2, `brain check`). `None` when there is no ledger yet or
    /// no engine has bound it.
    pub fn open_read_only(state_dir: &Path) -> anyhow::Result<Option<Self>> {
        let path = state_dir.join(FILE);
        if !path.is_file() {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .with_context(|| format!("opening the ledger {}", path.display()))?;
        conn.busy_timeout(Duration::from_secs(5))?;
        if get_meta(&conn, "workspace")?.is_none() {
            return Ok(None);
        }
        let workspace = read_meta(&conn, "workspace")?;
        let replica = read_meta(&conn, "replica")?;
        let stream = read_meta(&conn, "stream")?;
        Ok(Some(Self {
            conn,
            workspace,
            replica,
            stream,
            durable_commits: 0,
            newly_remote: 0,
            full_fsync: !crate::durable::plain_fsync(),
        }))
    }

    #[must_use]
    pub const fn workspace(&self) -> WorkspaceId {
        self.workspace
    }

    /// The replica this ledger's revisions are written by.
    #[must_use]
    pub const fn replica(&self) -> ReplicaId {
        self.replica
    }

    /// The stream this ledger publishes to.
    #[must_use]
    pub const fn stream(&self) -> StreamId {
        self.stream
    }

    /// Moves this ledger to a fresh stream, keeping its replica: used when the
    /// remote shows the ledger was rolled back behind its own stream.
    /// Placements are dropped and the outbox is published again from
    /// sequence 1.
    pub fn new_stream(&mut self) -> anyhow::Result<StreamId> {
        let tx = self.write()?;
        restream(&tx)?;
        let stream = read_meta(&tx, "stream")?;
        tx.commit()?;
        self.stream = stream;
        Ok(stream)
    }

    /// A short write transaction that takes the write lock up front.
    fn write(&mut self) -> rusqlite::Result<Transaction<'_>> {
        self.conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
    }

    /// Runs `work` in one write transaction whose commit is on the drive
    /// when this returns.
    ///
    /// The ledger runs `synchronous = NORMAL`, so a power cut can undo its
    /// last commits. That is harmless for a commit whose effects are redone
    /// from the ledger, and not for one followed by an effect outside it: a
    /// placement names a segment uploaded right after, and an apply row
    /// precedes a swap on disk (final review I3). Those commits go through
    /// here: `synchronous = FULL` with `fullfsync`, so the WAL is flushed
    /// with `F_FULLFSYNC` on macOS (a plain `fsync` under
    /// `BRAIN_TEST_PLAIN_FSYNC`), and back to `NORMAL` after.
    fn durably<T>(
        &mut self,
        work: impl FnOnce(&Transaction<'_>) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        self.conn.pragma_update(None, "synchronous", "FULL")?;
        self.conn
            .pragma_update(None, "fullfsync", self.full_fsync)?;
        let result = self
            .write()
            .map_err(anyhow::Error::from)
            .and_then(|tx| {
                let value = work(&tx)?;
                tx.commit()?;
                Ok(value)
            });
        let restored = self
            .conn
            .pragma_update(None, "fullfsync", false)
            .and_then(|()| self.conn.pragma_update(None, "synchronous", "NORMAL"));
        let value = result?;
        restored?;
        self.durable_commits += 1;
        Ok(value)
    }

    /// How many durable commits this connection made.
    #[must_use]
    pub const fn durable_commits(&self) -> u64 {
        self.durable_commits
    }
}

/// Opens or creates `<state_dir>/ledger.db` with its pragmas and every schema
/// step applied, and binds no identity.
fn connect(state_dir: &Path) -> anyhow::Result<Connection> {
    std::fs::create_dir_all(state_dir)
        .with_context(|| format!("creating the ledger directory {}", state_dir.display()))?;
    let path = state_dir.join(FILE);
    let mut conn = Connection::open(&path)
        .with_context(|| format!("opening the ledger {}", path.display()))?;
    conn.busy_timeout(Duration::from_secs(5))?;
    let mode: String =
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        bail!(
            "the ledger {} cannot use WAL mode (got {mode})",
            path.display()
        );
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    schema::migrate(&mut conn)?;
    Ok(conn)
}

/// Checks the stored identity against `workspace` and `hardware`, minting or
/// rebinding it as needed, in one transaction.
fn bind(
    conn: &mut Connection,
    workspace: WorkspaceId,
    hardware: &str,
) -> anyhow::Result<(ReplicaId, StreamId)> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    match get_meta(&tx, "workspace")? {
        None => {
            set_meta(&tx, "workspace", &workspace.to_string())?;
            set_meta(&tx, "next_ord", "1")?;
            rebind(&tx, hardware)?;
        }
        Some(stored) if stored != workspace.to_string() => {
            bail!("this ledger belongs to workspace {stored}, not to workspace {workspace}")
        }
        Some(_) => {
            if get_meta(&tx, "hardware")?.as_deref() != Some(hardware) {
                rebind(&tx, hardware)?;
            }
        }
    }
    let replica = read_meta(&tx, "replica")?;
    let stream = read_meta(&tx, "stream")?;
    tx.commit()?;
    Ok((replica, stream))
}

/// A fresh replica and stream for this machine.
fn rebind(tx: &Transaction<'_>, hardware: &str) -> anyhow::Result<()> {
    set_meta(tx, "hardware", hardware)?;
    set_meta(tx, "replica", &ReplicaId(uuid::Uuid::new_v4()).to_string())?;
    restream(tx)
}

/// A fresh stream. Placements under the old stream are dropped, so the
/// outbox is published again from sequence 1.
fn restream(tx: &Transaction<'_>) -> anyhow::Result<()> {
    set_meta(tx, "stream", &StreamId(uuid::Uuid::new_v4()).to_string())?;
    set_meta(tx, "next_seq", "1")?;
    tx.execute("DELETE FROM own_segments", [])?;
    tx.execute("UPDATE outbox SET seq = NULL, segment = NULL", [])?;
    Ok(())
}

fn get_meta(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
        row.get(0)
    })
    .optional()
}

fn set_meta(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
        [key, value],
    )?;
    Ok(())
}

/// A required meta value, parsed.
fn read_meta<T>(conn: &Connection, key: &str) -> anyhow::Result<T>
where
    T: std::str::FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    let text = get_meta(conn, key)?.with_context(|| format!("the ledger has no {key}"))?;
    text.parse()
        .with_context(|| format!("the ledger's {key} is unreadable: {text:?}"))
}
