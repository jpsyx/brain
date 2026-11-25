//! Genesis, the engine's part (plan unit M6.2, design 5, D6): the first
//! runner on the first Mac builds the store from a legacy-synced bucket
//! without uploading bytes the bucket already holds.
//!
//! A ledger that has never made contact starts a genesis when its engine is
//! opened with `EngineConfig::legacy_reuse`. From then on its ledger
//! remembers it, and every later engine resumes it whatever the setting,
//! until it is done:
//!
//! 1. The store check creates `format.json` as usual.
//! 2. Capture runs as usual and also takes each blob's SHA-1.
//! 3. Before the first placement, the legacy tree is listed once and the
//!    listing kept in `legacy_objects`.
//! 4. A blob the remote lacks is copied server-side from a legacy file at a
//!    path whose entry holds it, when the sizes are equal and the SHA-1s are
//!    equal, or, for a legacy file listed without one, the modification
//!    times are equal to the millisecond. Anything else is uploaded, and so
//!    is a blob whose copy failed.
//! 5. Once a reconcile capture of the whole root has finished and the outbox
//!    is empty, genesis is done: the listing and the SHA-1 column are
//!    dropped.
//!
//! The legacy tree is only read here. Brain's part, which raises the legacy
//! workspace manifest's minimum version first, is in Brain.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::ledger::{GenesisPhase, Ledger, Route};
use crate::model::Digest;
use crate::remote::Remote;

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

/// The legacy file a blob can be copied from, and how it matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    pub from: String,
    pub route: Route,
}

/// The engine's genesis state for one session.
#[derive(Debug, Default)]
pub(crate) struct Genesis {
    phase: Option<GenesisPhase>,
    listed: bool,
    /// Blobs whose copy failed in this session: they are uploaded.
    failed: BTreeSet<Digest>,
}

impl Genesis {
    /// Starts a genesis when `requested` on a ledger that has run none and
    /// made no contact, and resumes an unfinished one.
    pub fn open(ledger: &mut Ledger, requested: bool, now_ms: i64) -> anyhow::Result<Self> {
        let phase = match ledger.genesis_phase()? {
            None if requested && !ledger.contacted()? => {
                ledger.set_genesis_phase(GenesisPhase::Running, now_ms)?;
                Some(GenesisPhase::Running)
            }
            phase => phase,
        };
        let mut genesis = Self {
            phase,
            ..Self::default()
        };
        genesis.listed = genesis.active() && ledger.legacy_listed()?.is_some();
        Ok(genesis)
    }

    /// True while the legacy tree may be copied from.
    pub const fn active(&self) -> bool {
        matches!(
            self.phase,
            Some(GenesisPhase::Running | GenesisPhase::Captured)
        )
    }

    /// True while a genesis runs whose legacy tree is not listed yet.
    pub const fn unlisted(&self) -> bool {
        self.active() && !self.listed
    }

    /// A reconcile capture of the whole root finished.
    pub fn captured(&mut self, ledger: &mut Ledger, now_ms: i64) -> anyhow::Result<()> {
        if self.phase == Some(GenesisPhase::Running) {
            ledger.set_genesis_phase(GenesisPhase::Captured, now_ms)?;
            self.phase = Some(GenesisPhase::Captured);
        }
        Ok(())
    }

    /// Lists the legacy tree, once in the life of the genesis.
    pub fn list(&mut self, ledger: &mut Ledger, remote: &dyn Remote) -> anyhow::Result<()> {
        if self.unlisted() {
            let entries = remote.list_legacy()?;
            ledger.store_legacy_listing(&entries)?;
            self.listed = true;
        }
        Ok(())
    }

    /// The legacy file `digest`, of `len` bytes, can be copied from: at a
    /// path whose entry holds it, of the same size, with an equal SHA-1, or
    /// without one and with an equal modification time.
    pub fn source(
        &self,
        ledger: &Ledger,
        digest: Digest,
        len: u64,
    ) -> anyhow::Result<Option<Source>> {
        if !self.active() || !self.listed || self.failed.contains(&digest) {
            return Ok(None);
        }
        let sha1 = ledger.blob_sha1(digest)?.map(|sha1| hex(&sha1));
        for (path, entry) in ledger.entries_with(digest)? {
            let Some(legacy) = ledger.legacy_object(path.as_str())? else {
                continue;
            };
            if legacy.size != len {
                continue;
            }
            let route = match (&legacy.sha1, &sha1) {
                (Some(theirs), Some(ours)) if theirs == ours => Route::CopiedByHash,
                (None, _) if legacy.mod_time_ms == entry.mtime_ns.div_euclid(1_000_000) => {
                    Route::CopiedByTime
                }
                _ => continue,
            };
            return Ok(Some(Source {
                from: path.as_str().to_owned(),
                route,
            }));
        }
        Ok(None)
    }

    /// The copy of `digest` failed: it is uploaded instead.
    pub fn copy_failed(&mut self, digest: Digest) {
        self.failed.insert(digest);
    }

    /// Counts objects that reached the store during genesis.
    pub fn tally(
        &self,
        ledger: &mut Ledger,
        route: Route,
        files: u64,
        bytes: u64,
    ) -> anyhow::Result<()> {
        if self.active() && files > 0 {
            ledger.add_genesis_tally(route, files, bytes)?;
        }
        Ok(())
    }

    /// Ends genesis once the whole root was captured, nothing uploads, and
    /// the outbox is empty.
    pub fn finish(
        &mut self,
        ledger: &mut Ledger,
        uploading: bool,
        now_ms: i64,
    ) -> anyhow::Result<()> {
        if self.phase == Some(GenesisPhase::Captured) && !uploading && ledger.outbox()?.is_empty() {
            ledger.set_genesis_phase(GenesisPhase::Done, now_ms)?;
            self.phase = Some(GenesisPhase::Done);
            self.failed.clear();
        }
        Ok(())
    }
}

/// Lowercase hex, as listings carry a SHA-1.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}
