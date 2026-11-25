//! Genesis bookkeeping (plan unit M6.2, contract 5.4 schema step 11): the
//! phase and times in `meta`, each blob's SHA-1, the listing of the legacy
//! tree, and how many objects genesis copied or uploaded. The column and the
//! table are dropped when genesis is done; the `meta` keys stay as its
//! record.

use std::path::Path;

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use super::sql::{signed, unsigned};
use super::{FILE, Ledger, connect, get_meta, set_meta};
use crate::model::Digest;
use crate::remote::RemoteEntry;

const PHASE: &str = "genesis";
const STARTED: &str = "genesis_started";
const FINISHED: &str = "genesis_finished";
const LISTED: &str = "genesis_listed";

/// How far a ledger's genesis is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenesisPhase {
    /// Started: the legacy tree may be copied from.
    Running,
    /// A reconcile capture of the whole root finished: genesis is done once
    /// the outbox is empty.
    Captured,
    Done,
}

impl GenesisPhase {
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

/// How an object reached the store during genesis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Copied server-side from a legacy file whose SHA-1 matched.
    CopiedByHash,
    /// Copied server-side from a legacy file without a SHA-1 whose size and
    /// modification time matched.
    CopiedByTime,
    Uploaded,
}

impl Route {
    pub const ALL: [Self; 3] = [Self::CopiedByHash, Self::CopiedByTime, Self::Uploaded];

    const fn key(self) -> &'static str {
        match self {
            Self::CopiedByHash => "genesis_copied_hash",
            Self::CopiedByTime => "genesis_copied_time",
            Self::Uploaded => "genesis_uploaded",
        }
    }
}

/// One file of the stored legacy listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyObject {
    pub size: u64,
    /// Lowercase hex, when the backend listed one.
    pub sha1: Option<String>,
    pub mod_time_ms: i64,
}

impl Ledger {
    pub fn genesis_phase(&self) -> anyhow::Result<Option<GenesisPhase>> {
        let text = get_meta(&self.conn, PHASE)?;
        text.map(|text| {
            GenesisPhase::parse(&text)
                .ok_or_else(|| anyhow::anyhow!("the ledger's genesis phase is unknown: {text:?}"))
        })
        .transpose()
    }

    /// Moves genesis to `phase`, recording when it started or finished.
    pub fn set_genesis_phase(&mut self, phase: GenesisPhase, now_ms: i64) -> anyhow::Result<()> {
        let tx = self.write()?;
        set_meta(&tx, PHASE, phase.name())?;
        match phase {
            GenesisPhase::Running => set_meta(&tx, STARTED, &now_ms.to_string())?,
            GenesisPhase::Captured => {}
            GenesisPhase::Done => {
                set_meta(&tx, FINISHED, &now_ms.to_string())?;
                tx.execute_batch("DROP TABLE IF EXISTS legacy_objects")?;
                let has_sha1: bool = tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM pragma_table_info('blobs') WHERE name = 'sha1')",
                    [],
                    |row| row.get(0),
                )?;
                if has_sha1 {
                    tx.execute_batch("ALTER TABLE blobs DROP COLUMN sha1")?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// When genesis started and finished, ms since the epoch.
    pub fn genesis_times(&self) -> anyhow::Result<(Option<i64>, Option<i64>)> {
        let time = |key| -> anyhow::Result<Option<i64>> {
            Ok(get_meta(&self.conn, key)?
                .map(|text| text.parse())
                .transpose()?)
        };
        Ok((time(STARTED)?, time(FINISHED)?))
    }

    pub fn set_blob_sha1(&mut self, sha256: Digest, sha1: &[u8; 20]) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE blobs SET sha1 = ?2 WHERE sha256 = ?1",
            params![sha256, sha1.as_slice()],
        )?;
        Ok(())
    }

    pub fn blob_sha1(&self, sha256: Digest) -> anyhow::Result<Option<[u8; 20]>> {
        let bytes: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT sha1 FROM blobs WHERE sha256 = ?1",
                [sha256],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        Ok(bytes.and_then(|bytes| <[u8; 20]>::try_from(bytes).ok()))
    }

    /// Replaces the stored legacy listing with `entries`, in one transaction.
    pub fn store_legacy_listing(&mut self, entries: &[RemoteEntry]) -> anyhow::Result<()> {
        let tx = self.write()?;
        tx.execute("DELETE FROM legacy_objects", [])?;
        {
            let mut insert = tx.prepare(
                "INSERT OR REPLACE INTO legacy_objects (path, size, sha1, mod_time_ms)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for entry in entries {
                let sha1 = entry.sha1.as_deref().map(str::to_ascii_lowercase);
                insert.execute(params![
                    entry.key,
                    signed(entry.size)?,
                    sha1,
                    entry.mod_time_ms
                ])?;
            }
        }
        set_meta(&tx, LISTED, &entries.len().to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Drops the stored legacy listing of the ledger in `state_dir`, binding
    /// no identity; nothing when there is no ledger or no listing.
    pub fn forget_legacy_listing(state_dir: &Path) -> anyhow::Result<()> {
        if !state_dir.join(FILE).is_file() {
            return Ok(());
        }
        let mut conn = connect(state_dir)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM meta WHERE key = ?1", [LISTED])?;
        let listing: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'legacy_objects')",
            [],
            |row| row.get(0),
        )?;
        if listing {
            tx.execute("DELETE FROM legacy_objects", [])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// How many files the stored legacy listing held, once it is stored.
    pub fn legacy_listed(&self) -> anyhow::Result<Option<u64>> {
        Ok(get_meta(&self.conn, LISTED)?
            .map(|text| text.parse())
            .transpose()?)
    }

    pub fn legacy_object(&self, path: &str) -> anyhow::Result<Option<LegacyObject>> {
        Ok(self
            .conn
            .query_row(
                "SELECT size, sha1, mod_time_ms FROM legacy_objects WHERE path = ?1",
                [path],
                |row| {
                    Ok(LegacyObject {
                        size: unsigned(row.get(0)?)?,
                        sha1: row.get(1)?,
                        mod_time_ms: row.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    /// Counts `files` objects of `bytes` bytes that reached the store by
    /// `route`.
    pub fn add_genesis_tally(
        &mut self,
        route: Route,
        files: u64,
        bytes: u64,
    ) -> anyhow::Result<()> {
        let tx = self.write()?;
        let (known_files, known_bytes) = tally(&tx, route)?;
        let text = format!("{} {}", known_files + files, known_bytes + bytes);
        set_meta(&tx, route.key(), &text)?;
        tx.commit()?;
        Ok(())
    }

    /// The objects and bytes that reached the store by `route`.
    pub fn genesis_tally(&self, route: Route) -> anyhow::Result<(u64, u64)> {
        tally(&self.conn, route)
    }

    /// The distinct file contents capture recorded, and those of them the
    /// remote holds: count and bytes each.
    pub fn content_totals(&self) -> anyhow::Result<((u64, u64), (u64, u64))> {
        let totals = |filter: &str| -> anyhow::Result<(u64, u64)> {
            let (count, bytes): (i64, i64) = self.conn.query_row(
                &format!(
                    "SELECT COUNT(*), COALESCE(SUM(len), 0) FROM blobs
                     WHERE sha256 IN (SELECT sha256 FROM entries){filter}"
                ),
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            Ok((unsigned(count)?, unsigned(bytes)?))
        };
        Ok((totals("")?, totals(" AND remote = 1")?))
    }
}

fn tally(conn: &rusqlite::Connection, route: Route) -> anyhow::Result<(u64, u64)> {
    let Some(text) = get_meta(conn, route.key())? else {
        return Ok((0, 0));
    };
    let (files, bytes) = text
        .split_once(' ')
        .ok_or_else(|| anyhow::anyhow!("the ledger's {} is unreadable", route.key()))?;
    Ok((files.parse()?, bytes.parse()?))
}
