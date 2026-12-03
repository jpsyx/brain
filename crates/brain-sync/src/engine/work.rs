//! What a step is asked to do and what it reports (plan contract 5.8).

use crate::model::RelPath;

/// Which paths capture looks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capture {
    None,
    /// The hinted paths only.
    Hints,
    /// A stat-only walk of the whole root, plus the hinted paths.
    Reconcile,
}

/// The work a step is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Work {
    pub capture: Capture,
    pub publish: bool,
    pub discover: bool,
    pub materialize: bool,
    /// Record the tombstones the delete guard would hold back.
    pub confirm_deletes: bool,
}

impl Work {
    /// Everything: a reconcile capture, publish, discover and materialize.
    #[must_use]
    pub const fn all() -> Self {
        Self {
            capture: Capture::Reconcile,
            publish: true,
            discover: true,
            materialize: true,
            confirm_deletes: false,
        }
    }
}

/// One running transfer job, for progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferProgress {
    /// An upload, or a download.
    pub upload: bool,
    /// What moves: a workspace path, `<n> files`, or a store key.
    pub label: String,
    pub bytes: u64,
    pub total: Option<u64>,
}

/// What one step, or one `run_until_settled`, did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepReport {
    /// Revisions recorded by capture.
    pub captured: usize,
    /// Workspace files whose content capture read.
    pub hashed: usize,
    /// Revisions made durable on the remote.
    pub published: usize,
    /// Remote revisions inserted into the ledger.
    pub discovered: usize,
    /// A discover cycle completed: every remote stream was consumed (M4.2).
    /// After first contact only a cycle that `Work::discover` asked for
    /// reports it, never one the engine started by itself to apply a
    /// catch-up's next slice or report a failed catch-up, so a caller that
    /// times its polls by it keeps polling during a catch-up (M7.6 slice
    /// review I1).
    pub checked: bool,
    /// A discover cycle failed in this step (M5.2). Once the ledger has made
    /// first contact, such a failure ends the cycle without failing the
    /// step, so publishing and installing go on; the caller retries the
    /// discover later.
    pub discover_error: Option<String>,
    /// A repair the caller asked for with `Engine::request_repair` finished
    /// in this step (M5.2).
    pub repaired: Option<crate::repair::RepairReport>,
    /// Outbox revisions held back because a blob one of them needs is
    /// neither on the remote, nor staged, nor still in its workspace file:
    /// such a revision, and every later one sharing a target with a
    /// revision that waits.
    pub deferred: usize,
    /// Paths installed or removed by materialize.
    pub applied: Vec<RelPath>,
    /// Transfer jobs still running.
    pub in_flight: usize,
    /// One entry per running transfer job.
    pub transfers: Vec<TransferProgress>,
    /// Nothing is left to do for the requested work.
    pub settled: bool,
}
