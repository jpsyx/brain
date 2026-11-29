//! The status model (plan unit M4.3, contract 5.10, design 4.10): what a
//! workspace's sync is doing and what it last did, read from the ledger.
//!
//! The runner writes the `status` and `transfers` rows (see
//! `runner::report`); this module reads them together with the outbox and
//! the pending rows. [`read_only`] opens the ledger read-only and never
//! creates it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use super::activity::{status_values, transfers};
use super::leases::read_leases;
use super::pending::{PendingRow, read_pending};
use super::requests::{AttemptRow, read_attempts_from};
use super::sql::unsigned;
use super::{Board, FILE, get_meta};
use crate::engine::TransferProgress;
use crate::remote::RemoteCounts;
use crate::runner::{PassCounts, RunnerInfo};

/// What one finished pass, poll, or mid-pass publish did on the remote
/// (M7.1), stored as JSON in `attempts.detail`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AttemptDetail {
    /// Remote calls started through the transport during this attempt.
    pub calls: u64,
    /// Remote object downloads started during this attempt.
    pub downloads: u64,
    /// Local revisions captured during this attempt.
    pub captured: usize,
    /// Revisions made durable on the remote during this attempt.
    pub published: usize,
    /// Remote revisions inserted during this attempt.
    pub discovered: usize,
    /// Paths installed or removed during this attempt.
    pub applied: usize,
}

impl AttemptDetail {
    /// Combines remote call counts with what the pass's steps did.
    #[must_use]
    pub const fn from_pass(remote: RemoteCounts, counts: PassCounts) -> Self {
        Self {
            calls: remote.calls,
            downloads: remote.downloads,
            captured: counts.captured,
            published: counts.published,
            discovered: counts.discovered,
            applied: counts.applied,
        }
    }
}

/// The `status` keys the runner writes.
pub(crate) mod key {
    pub const PHASE: &str = "phase";
    pub const ERROR: &str = "error";
    pub const BACKOFF_UNTIL: &str = "backoff_until";
    pub const STARTED: &str = "started";
    pub const LAST_CHECK: &str = "last_check";
    pub const LAST_PUBLISH: &str = "last_publish";
    pub const LAST_APPLY: &str = "last_apply";
    pub const CONFLICTS: &str = "conflicts";
    pub const APPLY_GENERATION: &str = "apply_generation";
    /// The JSON `RepairReport` of the last repair (M5.2).
    pub const REPAIR: &str = "repair";
    /// The JSON `PassCounts` of the last pass that ended (M5.2).
    pub const LAST_PASS: &str = "last_pass";
}

/// What the runner is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Alive, with nothing to do.
    Idle,
    /// Reading workspace changes.
    Capturing,
    /// Uploading.
    Publishing,
    /// Looking for remote changes.
    Discovering,
    /// Downloading or installing, or other unsettled work.
    Applying,
    /// A step failed; the next try is due at `until_ms`.
    Backoff { until_ms: i64, error: String },
    /// No process holds the election lock.
    Stopped,
}

impl Phase {
    /// The `phase` value the runner stores.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Capturing => "capturing",
            Self::Publishing => "publishing",
            Self::Discovering => "discovering",
            Self::Applying => "applying",
            Self::Backoff { .. } => "backoff",
            Self::Stopped => "stopped",
        }
    }

    /// The phase the stored `values` show. A missing or unknown name is
    /// `Idle`.
    fn stored(values: &BTreeMap<String, String>) -> Self {
        match values.get(key::PHASE).map(String::as_str) {
            Some("capturing") => Self::Capturing,
            Some("publishing") => Self::Publishing,
            Some("discovering") => Self::Discovering,
            Some("applying") => Self::Applying,
            Some("backoff") => Self::Backoff {
                until_ms: number(values, key::BACKOFF_UNTIL).unwrap_or_default(),
                error: values.get(key::ERROR).cloned().unwrap_or_default(),
            },
            Some("stopped") => Self::Stopped,
            _ => Self::Idle,
        }
    }
}

/// A workspace's sync, as any process can read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// False until an engine has opened the ledger.
    pub prepared: bool,
    /// The store protocol this engine speaks.
    pub protocol: u32,
    /// The process holding the election lock.
    pub runner: Option<RunnerInfo>,
    /// `Stopped` when no process holds the lock, whatever the rows say.
    pub phase: Phase,
    /// When a discover cycle last completed, ms since the epoch.
    pub last_check_ms: Option<i64>,
    /// When a revision was last published.
    pub last_publish_ms: Option<i64>,
    /// When a path was last installed.
    pub last_apply_ms: Option<i64>,
    /// Local revisions waiting to publish.
    pub outbox: u64,
    pub pending: Vec<PendingRow>,
    /// Open conflicts, as of the end of the runner's last pass.
    pub conflicts: u64,
    /// The running transfers. Empty when no runner is alive.
    pub transfers: Vec<TransferProgress>,
    /// Rises by one each time a pass installed something.
    pub apply_generation: u64,
    /// What the last repair found (M5.2).
    pub last_repair: Option<crate::repair::RepairReport>,
    /// What the last pass that ended did (M5.2).
    pub last_pass: Option<crate::runner::PassCounts>,
    /// Every editor protection, by path and owner (M5.8).
    pub leases: Vec<(crate::model::RelPath, crate::lease::LeaseOwner)>,
}

impl Status {
    /// The status of a workspace with no ledger.
    #[must_use]
    pub fn unprepared(runner: Option<RunnerInfo>) -> Self {
        Self {
            prepared: false,
            protocol: crate::PROTOCOL,
            phase: if runner.is_some() {
                Phase::Idle
            } else {
                Phase::Stopped
            },
            runner,
            last_check_ms: None,
            last_publish_ms: None,
            last_apply_ms: None,
            outbox: 0,
            pending: Vec::new(),
            conflicts: 0,
            transfers: Vec::new(),
            apply_generation: 0,
            last_repair: None,
            last_pass: None,
            leases: Vec::new(),
        }
    }
}

impl Board {
    /// The status, with `runner` the lock's holder as `runner::owner` saw it.
    pub fn status(&self, runner: Option<RunnerInfo>) -> anyhow::Result<Status> {
        read(&self.conn, runner)
    }
}

/// Reads the status of the ledger in `state_dir` through a read-only
/// connection. A missing ledger is unprepared; nothing is created.
pub fn read_only(state_dir: &Path, runner: Option<RunnerInfo>) -> anyhow::Result<Status> {
    let path = state_dir.join(FILE);
    if !path.is_file() {
        return Ok(Status::unprepared(runner));
    }
    let conn = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_secs(5))?;
    read(&conn, runner)
}

/// Reads the kept `attempts` rows of the ledger in `state_dir` through a
/// read-only connection, oldest first. A missing ledger or older schema
/// returns an empty list; nothing is created.
pub fn read_attempts(state_dir: &Path) -> anyhow::Result<Vec<AttemptRow>> {
    let path = state_dir.join(FILE);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let conn = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_secs(5))?;
    let tx = conn.unchecked_transaction()?;
    if !tables(&tx)?.contains("attempts") {
        return Ok(Vec::new());
    }
    read_attempts_from(&tx)
}

/// Reads the status in one read transaction. Tables an older schema lacks
/// read as empty.
fn read(conn: &Connection, runner: Option<RunnerInfo>) -> anyhow::Result<Status> {
    let tx = conn.unchecked_transaction()?;
    let tables = tables(&tx)?;
    // A path can be protected before any engine opened the ledger.
    let leases = if tables.contains("leases") {
        crate::lease::parse_rows(read_leases(&tx)?)
    } else {
        Vec::new()
    };
    if !tables.contains("meta") || get_meta(&tx, "workspace")?.is_none() {
        return Ok(Status {
            leases,
            ..Status::unprepared(runner)
        });
    }
    let values = if tables.contains("status") {
        status_values(&tx)?
    } else {
        BTreeMap::new()
    };
    let alive = runner.is_some();
    let outbox: i64 = tx.query_row("SELECT COUNT(*) FROM outbox", [], |row| row.get(0))?;
    Ok(Status {
        prepared: true,
        protocol: crate::PROTOCOL,
        phase: if alive {
            Phase::stored(&values)
        } else {
            Phase::Stopped
        },
        runner,
        last_check_ms: number(&values, key::LAST_CHECK),
        last_publish_ms: number(&values, key::LAST_PUBLISH),
        last_apply_ms: number(&values, key::LAST_APPLY),
        outbox: unsigned(outbox)?,
        pending: read_pending(&tx)?,
        conflicts: number(&values, key::CONFLICTS).unwrap_or_default(),
        transfers: if alive && tables.contains("transfers") {
            transfers(&tx)?
        } else {
            Vec::new()
        },
        apply_generation: number(&values, key::APPLY_GENERATION).unwrap_or_default(),
        last_repair: values
            .get(key::REPAIR)
            .and_then(|text| serde_json::from_str(text).ok()),
        last_pass: values
            .get(key::LAST_PASS)
            .and_then(|text| serde_json::from_str(text).ok()),
        leases,
    })
}

fn tables(conn: &Connection) -> anyhow::Result<BTreeSet<String>> {
    let mut statement = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
    let rows = statement.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The number stored under `key`, if it is one.
pub(crate) fn number<T: std::str::FromStr>(
    values: &BTreeMap<String, String>,
    key: &str,
) -> Option<T> {
    values.get(key).and_then(|text| text.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn every_phase_reads_back_from_its_stored_name() {
        let backoff = Phase::Backoff {
            until_ms: 42,
            error: "down".to_owned(),
        };
        for phase in [
            Phase::Idle,
            Phase::Capturing,
            Phase::Publishing,
            Phase::Discovering,
            Phase::Applying,
            backoff,
            Phase::Stopped,
        ] {
            let stored = values(&[
                (key::PHASE, phase.name()),
                (key::BACKOFF_UNTIL, "42"),
                (key::ERROR, "down"),
            ]);
            assert_eq!(Phase::stored(&stored), phase);
        }
        assert_eq!(Phase::stored(&values(&[])), Phase::Idle);
        assert_eq!(Phase::stored(&values(&[(key::PHASE, "new")])), Phase::Idle);
    }
}
