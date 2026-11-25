//! What Brain reads of a genesis without binding the ledger (plan unit
//! M6.2): how far it is, its progress for the migration report, and the
//! one change Brain makes before an engine opens, dropping a listing a
//! rollback made stale.

use std::collections::BTreeMap;
use std::path::Path;

use crate::ledger::{GenesisPhase, Ledger, Route};

/// How a ledger's genesis stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenesisState {
    /// This ledger never ran one.
    None,
    Running,
    Done,
}

impl From<Option<GenesisPhase>> for GenesisState {
    fn from(phase: Option<GenesisPhase>) -> Self {
        match phase {
            None => Self::None,
            Some(GenesisPhase::Running | GenesisPhase::Captured) => Self::Running,
            Some(GenesisPhase::Done) => Self::Done,
        }
    }
}

/// A number of objects and their bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub files: u64,
    pub bytes: u64,
}

impl From<(u64, u64)> for Tally {
    fn from((files, bytes): (u64, u64)) -> Self {
        Self { files, bytes }
    }
}

/// Where a genesis stands, read from the ledger without binding it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub state: GenesisState,
    pub started_ms: Option<i64>,
    pub finished_ms: Option<i64>,
    /// How many files the listing of the legacy tree held, once listed.
    pub listed: Option<u64>,
    /// The distinct file contents capture recorded so far.
    pub files: Tally,
    /// Of those, the ones the remote holds.
    pub remote: Tally,
    pub copied_by_hash: Tally,
    pub copied_by_time: Tally,
    pub uploaded: Tally,
    /// Pending rows by kind name.
    pub pending: BTreeMap<String, u64>,
}

/// What a runner reads before it opens the engine, to choose its mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LedgerState {
    /// The ledger's first discover cycle completed (C16).
    pub contacted: bool,
    pub genesis: GenesisState,
}

/// How far the ledger in `state_dir` is. Binds and creates nothing; a
/// missing or unbound ledger has made no contact and run no genesis.
///
/// # Errors
///
/// When the ledger exists and cannot be read.
pub fn ledger_state(state_dir: &Path) -> anyhow::Result<LedgerState> {
    let Some(ledger) = Ledger::open_read_only(state_dir)? else {
        return Ok(LedgerState {
            contacted: false,
            genesis: GenesisState::None,
        });
    };
    Ok(LedgerState {
        contacted: ledger.contacted()?,
        genesis: ledger.genesis_phase()?.into(),
    })
}

/// The progress of the genesis of the ledger in `state_dir`, `None` when it
/// never ran one. Binds and creates nothing.
///
/// # Errors
///
/// When the ledger exists and cannot be read.
pub fn progress(state_dir: &Path) -> anyhow::Result<Option<Progress>> {
    let Some(ledger) = Ledger::open_read_only(state_dir)? else {
        return Ok(None);
    };
    let Some(phase) = ledger.genesis_phase()? else {
        return Ok(None);
    };
    let (started_ms, finished_ms) = ledger.genesis_times()?;
    let (files, remote) = ledger.content_totals()?;
    let mut pending: BTreeMap<String, u64> = BTreeMap::new();
    for row in ledger.pending()? {
        *pending.entry(row.kind.as_str().to_owned()).or_default() += 1;
    }
    Ok(Some(Progress {
        state: Some(phase).into(),
        started_ms,
        finished_ms,
        listed: ledger.legacy_listed()?,
        files: files.into(),
        remote: remote.into(),
        copied_by_hash: ledger.genesis_tally(Route::CopiedByHash)?.into(),
        copied_by_time: ledger.genesis_tally(Route::CopiedByTime)?.into(),
        uploaded: ledger.genesis_tally(Route::Uploaded)?.into(),
        pending,
    }))
}

/// Drops the legacy listing of the ledger in `state_dir`.
///
/// The next engine lists the legacy tree again. Brain calls it before the
/// engine opens when a rollback lowered the legacy manifest while a genesis
/// was unfinished: the legacy tree may have changed since it was listed.
/// Binds nothing; a missing ledger has no listing.
///
/// # Errors
///
/// When the ledger exists and cannot be written.
pub fn forget_listing(state_dir: &Path) -> anyhow::Result<()> {
    Ledger::forget_legacy_listing(state_dir)
}
