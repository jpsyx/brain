//! The migration report (plan units M6.2, M6.3 and M6.4).
//!
//! `<state_dir>/migration-report.json` is rewritten by the runner while a
//! genesis or a join advances; `brain sync status` shows a row from it
//! (`line`).

mod line;
mod reporter;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context as _, Result};
use brain_sync::genesis::{GenesisState, Progress, Tally};
use brain_sync::join::{JoinProgress, JoinState};
use serde::{Deserialize, Serialize};

use super::legacy_copies::Tidied;
pub use line::{copies, hint, line};
pub use reporter::Reporter;

/// The report's file name in the engine's state directory.
pub const FILE: &str = "migration-report.json";

/// A number of files and their bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Count {
    pub files: u64,
    pub bytes: u64,
}

/// What a migration did so far. A join fills `join` and leaves the
/// genesis counts empty.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    /// `genesis` or `join`.
    pub mode: String,
    pub started_ms: Option<i64>,
    /// Set once the migration is done.
    pub finished_ms: Option<i64>,
    /// The distinct file contents captured, and their bytes.
    pub files: u64,
    pub bytes: u64,
    /// Of those, the ones the store holds.
    pub in_store: Count,
    pub copied_by_hash: Count,
    pub copied_by_time: Count,
    pub uploaded: Count,
    /// Paths not syncing, by kind.
    pub pending: BTreeMap<String, u64>,
    /// How many files the legacy tree listed.
    pub legacy_listed: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub join: Option<Joined>,
    /// What the legacy conflict-copy cleanup did, once it ran (M6.4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy_copies: Option<Tidied>,
}

/// What a join found: each path it saw first, by what it was.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Joined {
    /// Local files that held what the store held.
    pub adopted: u64,
    /// The store's files written where none was.
    pub installed: u64,
    /// Local files the store knew nothing of.
    pub published: u64,
    /// Each path both held differently, with the side whose version was
    /// newer: `local` or `remote`.
    pub differing: BTreeMap<String, String>,
    /// Task rows only this Mac held, published as new.
    pub local_rows: u64,
}

impl From<Tally> for Count {
    fn from(tally: Tally) -> Self {
        Self {
            files: tally.files,
            bytes: tally.bytes,
        }
    }
}

impl Report {
    /// The report of a genesis from its progress.
    #[must_use]
    pub fn of_genesis(progress: &Progress) -> Self {
        Self {
            mode: "genesis".to_owned(),
            started_ms: progress.started_ms,
            finished_ms: (progress.state == GenesisState::Done)
                .then_some(progress.finished_ms)
                .flatten(),
            files: progress.files.files,
            bytes: progress.files.bytes,
            in_store: progress.remote.into(),
            copied_by_hash: progress.copied_by_hash.into(),
            copied_by_time: progress.copied_by_time.into(),
            uploaded: progress.uploaded.into(),
            pending: progress.pending.clone(),
            legacy_listed: progress.listed,
            join: None,
            legacy_copies: None,
        }
    }

    /// The report of a join from what it found.
    #[must_use]
    pub fn of_join(progress: &JoinProgress) -> Self {
        Self {
            mode: "join".to_owned(),
            started_ms: progress.started_ms,
            finished_ms: (progress.state == JoinState::Done)
                .then_some(progress.finished_ms)
                .flatten(),
            join: Some(Joined {
                adopted: progress.adopted,
                installed: progress.installed,
                published: progress.published,
                differing: progress
                    .differing
                    .iter()
                    .map(|(path, newer)| (path.clone(), newer.as_str().to_owned()))
                    .collect(),
                local_rows: progress.local_rows,
            }),
            ..Self::default()
        }
    }
}

/// The report of `state_dir`, `None` when there is none.
///
/// # Errors
///
/// When the file exists and cannot be read.
pub fn read(state_dir: &Path) -> Result<Option<Report>> {
    let path = state_dir.join(FILE);
    match fs::read(&path) {
        Ok(bytes) => Ok(Some(
            serde_json::from_slice(&bytes)
                .with_context(|| format!("reading {}", path.display()))?,
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

/// Replaces the report of `state_dir` whole.
///
/// # Errors
///
/// When the file cannot be written.
pub fn write(state_dir: &Path, report: &Report) -> Result<()> {
    let path = state_dir.join(FILE);
    let part = state_dir.join(format!("{FILE}.part"));
    let mut bytes = serde_json::to_vec_pretty(report)?;
    bytes.push(b'\n');
    fs::write(&part, bytes)
        .and_then(|()| fs::rename(&part, &path))
        .with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests;
