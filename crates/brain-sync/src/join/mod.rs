//! A join (plan unit M6.3, design 5): the first contact of a ledger with a
//! store that already holds revisions, as on the second Mac of a migration.
//!
//! The rules are the engine's first-contact rules (C16, contract 5.3): the
//! first discover cycle completes before the first capture, a local file
//! holding the remote winner's value is adopted with no revision and no
//! download, a remote path missing locally is installed and never read as a
//! deletion, and a local file that differs becomes a candidate stamped with
//! its modification time, so the newer one wins and the other is
//! restorable.
//!
//! What this module adds is the record of what the join found. It starts
//! when the first discover cycle completes on a ledger that runs no genesis
//! and finds revisions of another replica. Until it is done, each path seen
//! for the first time is noted: adopted, published as new, or differing
//! with the newer side, by capture and by a document's guarded write;
//! installed, by the install's commit. Table rows only this replica held
//! are noted too. It is done once a reconcile capture of the whole root has
//! finished and the engine is quiet: nothing to capture, publish, discover
//! or install.

mod views;

use crate::ledger::{JoinNote, JoinPhase, Ledger};
use crate::model::{RelPath, ReplicaId, Target};
use crate::register::Candidate;

pub use crate::ledger::Newer;
pub use views::{JoinProgress, JoinState, progress};

/// The engine's join state for one session.
#[derive(Debug, Default)]
pub(crate) struct Join {
    phase: Option<JoinPhase>,
}

impl Join {
    pub fn open(ledger: &Ledger) -> anyhow::Result<Self> {
        Ok(Self {
            phase: ledger.join_phase()?,
        })
    }

    /// The first discover cycle completed. A join starts unless a genesis
    /// runs or the store held no revision of another replica.
    pub fn contact(
        &mut self,
        ledger: &mut Ledger,
        genesis: bool,
        now_ms: i64,
    ) -> anyhow::Result<()> {
        if self.phase.is_none() && !genesis && ledger.knows_others()? {
            ledger.set_join_phase(JoinPhase::Running, now_ms)?;
            self.phase = Some(JoinPhase::Running);
        }
        Ok(())
    }

    /// True while paths seen for the first time are noted.
    pub const fn active(&self) -> bool {
        matches!(
            self.phase,
            Some(JoinPhase::Running | JoinPhase::Captured)
        )
    }

    /// A reconcile capture of the whole root finished.
    pub fn captured(&mut self, ledger: &mut Ledger, now_ms: i64) -> anyhow::Result<()> {
        if self.phase == Some(JoinPhase::Running) {
            ledger.set_join_phase(JoinPhase::Captured, now_ms)?;
            self.phase = Some(JoinPhase::Captured);
        }
        Ok(())
    }

    /// Ends the join once the whole root was captured and the engine is
    /// `quiet`.
    pub fn finish(&mut self, ledger: &mut Ledger, quiet: bool, now_ms: i64) -> anyhow::Result<()> {
        if self.phase == Some(JoinPhase::Captured) && quiet {
            ledger.set_join_phase(JoinPhase::Done, now_ms)?;
            self.phase = Some(JoinPhase::Done);
        }
        Ok(())
    }

    /// Notes what a first sight of `path` found, while the join runs.
    /// Written before the change it describes is recorded, and keyed by
    /// path, so a crash in between notes it again when the path is looked
    /// at again.
    pub fn note(
        &self,
        ledger: &mut Ledger,
        path: &RelPath,
        note: JoinNote,
        rows: &[Target],
    ) -> anyhow::Result<()> {
        if self.active() {
            ledger.note_join(path, note, rows)?;
        }
        Ok(())
    }
}

/// Which side of a difference is newer: the joining replica's version,
/// recorded at `at`, against the remote `winner`, by the register's order.
pub(crate) fn newer(at: i64, replica: ReplicaId, winner: &Candidate) -> Newer {
    if (at, replica) > (winner.at, winner.replica) {
        Newer::Local
    } else {
        Newer::Remote
    }
}
