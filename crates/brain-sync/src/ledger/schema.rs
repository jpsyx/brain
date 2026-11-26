//! The ledger's DDL as forward-only steps. Step `n` (from 1) takes the schema
//! from version `n - 1` to `n`. Later milestones append steps and never edit
//! an existing one.

use anyhow::bail;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};

type Step = fn(&Transaction<'_>) -> rusqlite::Result<()>;

const STEPS: [Step; 12] = [m1, m2, m3, m4, m5, m6, m7, m8, m9, m10, m11, m12];

/// The schema version this engine writes.
const VERSION: usize = STEPS.len();

/// Applies every step past the stored version, in one transaction. Refuses a
/// ledger written by a newer engine.
pub(super) fn migrate(conn: &mut Connection) -> anyhow::Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current = stored_version(&tx)?;
    if current > VERSION {
        bail!(
            "the ledger has schema version {current}, newer than this engine's {VERSION}; \
             update brain to open it"
        );
    }
    for (index, step) in STEPS.iter().enumerate().skip(current) {
        step(&tx)?;
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('schema_version', ?1)",
            [(index + 1).to_string()],
        )?;
    }
    tx.commit()?;
    Ok(())
}

fn stored_version(tx: &Transaction<'_>) -> anyhow::Result<usize> {
    let has_meta: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta')",
        [],
        |row| row.get(0),
    )?;
    if !has_meta {
        return Ok(0);
    }
    let text: Option<String> = tx
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(text.as_deref().map_or(Ok(0), str::parse)?)
}

fn m1(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;

         CREATE TABLE entries (
           path TEXT PRIMARY KEY,
           size INTEGER NOT NULL, mtime_ns INTEGER NOT NULL, inode INTEGER NOT NULL,
           sha256 BLOB NOT NULL
         ) WITHOUT ROWID;

         CREATE TABLE revisions (
           id BLOB PRIMARY KEY, replica BLOB NOT NULL, at INTEGER NOT NULL, actor TEXT NOT NULL,
           stream BLOB, seq INTEGER,
           body TEXT NOT NULL
         ) WITHOUT ROWID;
         CREATE UNIQUE INDEX revisions_place ON revisions(stream, seq) WHERE stream IS NOT NULL;

         CREATE TABLE mutations (
           target TEXT NOT NULL, rev BLOB NOT NULL, doc TEXT,
           replica BLOB NOT NULL, at INTEGER NOT NULL, value TEXT NOT NULL, mtime_ms INTEGER,
           PRIMARY KEY (target, rev)
         ) WITHOUT ROWID;
         CREATE INDEX mutations_doc ON mutations(doc) WHERE doc IS NOT NULL;

         CREATE TABLE candidates (
           target TEXT NOT NULL, rev BLOB NOT NULL, doc TEXT, PRIMARY KEY (target, rev)
         ) WITHOUT ROWID;
         CREATE INDEX candidates_doc ON candidates(doc) WHERE doc IS NOT NULL;
         CREATE TABLE observed (target TEXT NOT NULL, rev BLOB NOT NULL, PRIMARY KEY (target, rev)) WITHOUT ROWID;
         CREATE TABLE shown (target TEXT NOT NULL, rev BLOB NOT NULL, PRIMARY KEY (target, rev)) WITHOUT ROWID;
         CREATE TABLE disk (target TEXT PRIMARY KEY, doc TEXT, value TEXT NOT NULL) WITHOUT ROWID;
         CREATE INDEX disk_doc ON disk(doc) WHERE doc IS NOT NULL;
         CREATE TABLE dirty (target TEXT PRIMARY KEY, doc TEXT) WITHOUT ROWID;

         CREATE TABLE outbox (
           rev BLOB PRIMARY KEY, ord INTEGER NOT NULL UNIQUE,
           seq INTEGER, segment TEXT
         ) WITHOUT ROWID;

         CREATE TABLE own_segments (
           first INTEGER PRIMARY KEY, last INTEGER NOT NULL, name TEXT NOT NULL
         ) WITHOUT ROWID;

         CREATE TABLE cursors (
           stream BLOB PRIMARY KEY, seq INTEGER NOT NULL,
           head_mtime_ms INTEGER, head_size INTEGER
         ) WITHOUT ROWID;

         CREATE TABLE blobs (
           sha256 BLOB PRIMARY KEY, len INTEGER NOT NULL,
           staged INTEGER NOT NULL,
           remote INTEGER NOT NULL
         ) WITHOUT ROWID;",
    )
}

/// M2: per-path problems (keyed by path and kind, so the workspace row `.`
/// can carry several kinds at once) and the journal of file replacements.
fn m2(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE pending (
           path TEXT NOT NULL, kind TEXT NOT NULL, detail TEXT NOT NULL, since INTEGER NOT NULL,
           PRIMARY KEY (path, kind)
         ) WITHOUT ROWID;

         CREATE TABLE applies (
           path TEXT PRIMARY KEY, rev BLOB NOT NULL, install TEXT NOT NULL,
           inode INTEGER NOT NULL,
           state TEXT NOT NULL, started INTEGER NOT NULL
         ) WITHOUT ROWID;",
    )
}

/// M2.4: the fingerprint the path had when an install revalidated it, so the
/// file a swap displaced is judged against it and not against an `entries`
/// row a later capture may have changed. NULL when the path was absent.
fn m3(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "ALTER TABLE applies ADD COLUMN prior_size INTEGER;
         ALTER TABLE applies ADD COLUMN prior_mtime_ns INTEGER;
         ALTER TABLE applies ADD COLUMN prior_inode INTEGER;
         ALTER TABLE applies ADD COLUMN prior_sha256 BLOB;",
    )
}

/// M2 review: indexes for the lookups by content digest (re-staging a lost
/// blob from a workspace file) and by segment name (the publish pump).
fn m4(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE INDEX entries_sha256 ON entries(sha256);
         CREATE INDEX own_segments_name ON own_segments(name);",
    )
}

/// M2 review: when each target last became dirty, so resolve looks only at
/// what changed since it last looked. `meta.mark` is the newest mark given.
fn m5(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "ALTER TABLE dirty ADD COLUMN mark INTEGER NOT NULL DEFAULT 0;
         CREATE INDEX dirty_mark ON dirty(mark);
         INSERT OR IGNORE INTO meta (key, value) VALUES ('mark', '0');",
    )
}

/// M3.2: the journal of guarded document writes. A row is committed before
/// the adapter writes and removed with the write's commit, so a restart can
/// tell from the file's fingerprint whether the write happened, and finish
/// it from the cells that were asked for. `prior_*` is NULL when the file
/// was absent.
fn m6(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE documents (
           path TEXT PRIMARY KEY, desired TEXT NOT NULL,
           prior_size INTEGER, prior_mtime_ns INTEGER, prior_inode INTEGER,
           started INTEGER NOT NULL
         ) WITHOUT ROWID;",
    )
}

/// M3.2 unit review: what the adapter wrote and the file's fingerprint
/// right after, set once the adapter returns. Recovery finishes a write
/// only when it can tell the adapter's file from a person's later save:
/// with them, by the fingerprint; without them, only when the file holds
/// exactly the desired cells.
fn m7(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "ALTER TABLE documents ADD COLUMN written TEXT;
         ALTER TABLE documents ADD COLUMN after_size INTEGER;
         ALTER TABLE documents ADD COLUMN after_mtime_ns INTEGER;
         ALTER TABLE documents ADD COLUMN after_inode INTEGER;",
    )
}

/// M4.2: the runner's tables. Clients insert `requests` rows and the runner
/// serves them; `attempts` records each pass and each failed step;
/// `status` and `transfers` are what the runner last reported; `frontends`
/// holds one heartbeat per process that keeps the runner alive.
fn m8(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE requests (
           id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL,
           args TEXT NOT NULL,
           created INTEGER NOT NULL, done INTEGER, outcome TEXT
         );
         CREATE TABLE attempts (
           id INTEGER PRIMARY KEY AUTOINCREMENT, started INTEGER NOT NULL, finished INTEGER,
           phase TEXT NOT NULL, outcome TEXT, detail TEXT
         );
         CREATE TABLE status (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
         CREATE TABLE transfers (
           job INTEGER PRIMARY KEY, direction TEXT NOT NULL, label TEXT NOT NULL,
           bytes INTEGER NOT NULL, total INTEGER, updated INTEGER NOT NULL
         );
         CREATE TABLE frontends (pid INTEGER PRIMARY KEY, heartbeat INTEGER NOT NULL);",
    )
}

/// M5.7: what the pass that served a request did, as JSON `PassCounts`, so
/// a client reports its own request even after a later pass ended.
fn m9(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch("ALTER TABLE requests ADD COLUMN counts TEXT;")
}

/// M5.8: editor protection. One row per path and owner: `manual`, or
/// `pid:<pid>:<start>` for a process whose start time the probe compares.
fn m10(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE leases (
           path TEXT NOT NULL, owner TEXT NOT NULL,
           created INTEGER NOT NULL, PRIMARY KEY (path, owner)
         ) WITHOUT ROWID;",
    )
}

/// M6.2: genesis. Each blob's SHA-1, taken in capture's streaming pass, and
/// the listing of the legacy tree, so a blob the legacy tree already holds
/// is copied server-side. Genesis drops both when it is done
/// (`Ledger::finish_genesis`).
fn m11(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "ALTER TABLE blobs ADD COLUMN sha1 BLOB;
         CREATE TABLE legacy_objects (
           path TEXT PRIMARY KEY, size INTEGER NOT NULL, sha1 TEXT, mod_time_ms INTEGER NOT NULL
         ) WITHOUT ROWID;",
    )
}

/// M6.3: a join. What the first contact with a store holding revisions
/// found at each path it saw first (`found`: adopted, installed, published
/// or differing, with the newer side in `newer` for a difference), and the
/// table rows only this replica held, by target key. Kept as the join's
/// record once it is done.
fn m12(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE join_paths (
           path TEXT PRIMARY KEY, found TEXT NOT NULL, newer TEXT
         ) WITHOUT ROWID;
         CREATE TABLE join_rows (target TEXT PRIMARY KEY) WITHOUT ROWID;",
    )
}
