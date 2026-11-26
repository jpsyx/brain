//! What Brain reads of a join without binding the ledger (plan unit M6.3):
//! how far it is and what it found, for the migration report.

use std::collections::BTreeMap;
use std::path::Path;

use crate::ledger::{JoinPhase, Ledger, Newer};

/// How a ledger's join stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinState {
    Running,
    Done,
}

/// What a join found so far, read from the ledger without binding it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinProgress {
    pub state: JoinState,
    pub started_ms: Option<i64>,
    pub finished_ms: Option<i64>,
    /// Local files and documents that held what the store held.
    pub adopted: u64,
    /// Files and documents written where none was.
    pub installed: u64,
    /// Local files and documents the store knew nothing of.
    pub published: u64,
    /// Paths both held differently, with the newer side.
    pub differing: BTreeMap<String, Newer>,
    /// Table rows only this replica held, published as new.
    pub local_rows: u64,
}

/// The join of the ledger in `state_dir`, `None` when it never ran one.
/// Binds and creates nothing.
///
/// # Errors
///
/// When the ledger exists and cannot be read.
pub fn progress(state_dir: &Path) -> anyhow::Result<Option<JoinProgress>> {
    let Some(ledger) = Ledger::open_read_only(state_dir)? else {
        return Ok(None);
    };
    let Some(phase) = ledger.join_phase()? else {
        return Ok(None);
    };
    let (started_ms, finished_ms) = ledger.join_times()?;
    let counts = ledger.join_counts()?;
    Ok(Some(JoinProgress {
        state: if phase == JoinPhase::Done {
            JoinState::Done
        } else {
            JoinState::Running
        },
        started_ms,
        finished_ms,
        adopted: counts.adopted,
        installed: counts.installed,
        published: counts.published,
        differing: counts.differing,
        local_rows: counts.local_rows,
    }))
}
