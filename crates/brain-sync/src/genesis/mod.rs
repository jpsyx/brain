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
//! 3. The legacy tree is listed once, by a job in the listing slot that a
//!    step never waits for, taking its turn there with catch-ups and repair,
//!    and the listing kept in `legacy_objects`. No blob moves until it is
//!    kept; a failed listing is tried again later. A listing still running
//!    when genesis ends is polled until it ends and dropped, so it never
//!    keeps the slot.
//! 4. A blob the remote lacks is copied server-side from a legacy file at a
//!    path whose entry holds it, when the sizes are equal and the SHA-1s are
//!    equal, or, for a legacy file listed without one, the modification
//!    times are equal to the millisecond. A finished copy is checked before
//!    its blob counts as remote (`check`); a bad one is deleted and the blob
//!    uploaded. Anything else is uploaded, and so is a blob whose copy
//!    failed.
//! 5. Once a reconcile capture that read the whole root has finished and
//!    the outbox is empty, genesis is done: the listing and the SHA-1 column
//!    are dropped.
//!
//! The legacy tree is only read here. Brain's part, which raises the legacy
//! workspace manifest's minimum version first, is in Brain.

mod check;
mod views;

use std::collections::BTreeSet;

use crate::layout;
use crate::ledger::{GenesisPhase, Ledger, LegacyObject, Route};
use crate::model::Digest;
use crate::remote::{JobId, Remote};
use crate::transfer::{Poll, Slot, Transfers};
use check::Look;

pub use views::{
    GenesisState, LedgerState, Progress, Tally, forget_listing, ledger_state, progress,
};

/// The listing's label in progress reports, and its key for retries.
const LISTING: &str = "the legacy tree's listing";

/// The legacy file a blob can be copied from, how it matched, and what the
/// listing said of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    pub from: String,
    pub route: Route,
    pub listed: LegacyObject,
}

/// The engine's genesis state for one session.
#[derive(Debug, Default)]
pub(crate) struct Genesis {
    phase: Option<GenesisPhase>,
    listed: bool,
    /// The listing job, while it runs.
    listing: Option<JobId>,
    /// Blobs whose copy failed in this session: they are uploaded.
    failed: BTreeSet<Digest>,
    /// Blobs whose rejected copy left an object that is not deleted yet.
    spoiled: BTreeSet<Digest>,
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

    /// Starts the listing of the legacy tree, once in the life of the
    /// genesis, when its turn at the listing slot comes (catch-ups and
    /// repair share the slot, M7.6 B11). Never waits for it. A start that
    /// fails is not the step's error: it is tried again after the retry
    /// delay of a failed transfer.
    pub fn list(&mut self, remote: &dyn Remote, transfers: &mut Transfers, now_ms: i64) {
        if !self.unlisted() || self.listing.is_some() {
            return;
        }
        transfers.queue(Slot::Listing, LISTING);
        if transfers.turn(Slot::Listing, LISTING, now_ms) {
            let started =
                transfers.start(remote, Slot::Listing, LISTING.to_owned(), None, |remote| {
                    remote.start_list_legacy()
                });
            match started {
                Ok(job) => self.listing = job,
                Err(error) => {
                    transfers.log(&format!(
                        "brain-sync genesis: starting the legacy listing failed: {error:#}; retrying later"
                    ));
                    transfers.failed([LISTING], now_ms);
                }
            }
        }
    }

    /// Polls the listing's job while one runs, on every step, and keeps its
    /// entries while the genesis still waits for them. A job that outlived
    /// that need (a genesis that ended once repair uploaded its blobs) is
    /// polled until it ends and its entries dropped, so it never keeps the
    /// listing slot for the session. A failure is not the step's error: a
    /// genesis that still needs the listing tries again after the retry
    /// delay of a failed transfer.
    pub fn harvest(
        &mut self,
        ledger: &mut Ledger,
        remote: &dyn Remote,
        transfers: &mut Transfers,
        now_ms: i64,
    ) -> anyhow::Result<()> {
        let Some(job) = self.listing else {
            return Ok(());
        };
        let wanted = self.unlisted();
        match transfers.poll(remote, job) {
            Poll::Running => {}
            Poll::Lost => self.listing = None,
            Poll::Failed(error) => {
                transfers.log(&format!(
                    "brain-sync genesis: the legacy listing failed: {error:#}; retrying later"
                ));
                self.listing = None;
                if wanted {
                    transfers.failed([LISTING], now_ms);
                }
            }
            Poll::Done => {
                self.listing = None;
                if !wanted {
                    return Ok(());
                }
                match remote.legacy_listing(job) {
                    Ok(entries) => {
                        transfers.log(&format!(
                            "brain-sync genesis: the legacy listing holds {} entries",
                            entries.len()
                        ));
                        ledger.store_legacy_listing(&entries)?;
                        self.listed = true;
                        transfers.succeeded([LISTING]);
                    }
                    Err(error) => {
                        transfers.log(&format!(
                            "brain-sync genesis: reading the legacy listing failed: {error}; retrying later"
                        ));
                        transfers.failed([LISTING], now_ms);
                    }
                }
            }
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
                listed: legacy,
            }));
        }
        Ok(None)
    }

    /// The copy of `digest` failed: it is uploaded instead.
    pub fn copy_failed(&mut self, digest: Digest) {
        self.failed.insert(digest);
    }

    /// Whether the object a finished copy of `digest` (`len` bytes) wrote
    /// holds what was matched: its size, and its SHA-1 when the remote lists
    /// one; otherwise the source must still be what the listing said. A
    /// rejected copy's blob is uploaded, and an object it left is deleted
    /// first (`clean`). Two direct calls at most.
    pub fn check_copy(
        &mut self,
        ledger: &Ledger,
        remote: &dyn Remote,
        digest: Digest,
        len: u64,
        source: &Source,
    ) -> anyhow::Result<bool> {
        let dest = remote.stat(&layout::object(&digest))?;
        let ours = ledger.blob_sha1(digest)?.map(|sha1| hex(&sha1));
        let good = match check::destination(dest.as_ref(), len, ours.as_deref()) {
            Look::Good => true,
            Look::Bad => false,
            Look::AskSource => {
                let now = remote.stat_legacy(&source.from)?;
                check::unchanged(now.as_ref(), &source.listed)
            }
        };
        if !good {
            self.failed.insert(digest);
            if dest.is_some() {
                self.spoiled.insert(digest);
                self.clean(remote, digest);
            }
        }
        Ok(good)
    }

    /// Deletes the object a rejected copy of `digest` left. True when none
    /// is left, so its upload may start; a failed delete is tried again on
    /// the next scan.
    pub fn clean(&mut self, remote: &dyn Remote, digest: Digest) -> bool {
        if !self.spoiled.contains(&digest) {
            return true;
        }
        let deleted = remote.delete(&layout::object(&digest)).is_ok();
        if deleted {
            self.spoiled.remove(&digest);
        }
        deleted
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
            self.spoiled.clear();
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
