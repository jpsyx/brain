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

/// What one step, or one `run_until_settled`, did. `transfers` of contract
/// 5.8 arrives with M2.5.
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
    /// Outbox revisions held back because a blob one of them needs is
    /// neither on the remote, nor staged, nor still in its workspace file.
    /// The first such revision and every later one wait (M1 publishes in
    /// order).
    pub deferred: usize,
    /// Paths installed or removed by materialize.
    pub applied: Vec<RelPath>,
    /// Transfer jobs still running.
    pub in_flight: usize,
    /// Nothing is left to do for the requested work.
    pub settled: bool,
}
