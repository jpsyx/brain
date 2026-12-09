//! What requests ask of a pass, and the work of each step of one (plan unit
//! M4.2). Pure.
//!
//! A pass is the span from the step that started work to the step that
//! reports settled. It serves the requests the runner had read when it
//! started; a request read later waits for the next pass.

use serde::{Deserialize, Serialize};

use crate::client::{RequestArgs, RequestKind};
use crate::engine::{Capture, StepReport, Work};
use crate::remote::RemoteCounts;

/// What one pass did (M5.2): stored as `status.last_pass` when it ends, so
/// `brain sync` can say what its request did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PassCounts {
    /// Local revisions recorded.
    pub captured: usize,
    /// Revisions made durable on the remote.
    pub published: usize,
    /// Remote revisions inserted.
    pub discovered: usize,
    /// Paths installed or removed.
    pub applied: usize,
}

impl PassCounts {
    /// Adds what `report`'s step did.
    pub fn note(&mut self, report: &StepReport) {
        self.captured += report.captured;
        self.published += report.published;
        self.discovered += report.discovered;
        self.applied += report.applied.len();
    }
}

/// What open requests ask of the next pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Asks {
    /// A reconcile capture.
    pub reconcile: bool,
    /// A discover cycle that starts after the request.
    pub discover: bool,
    pub confirm_deletes: bool,
    /// The remote consistency check (M5.2).
    pub repair: bool,
}

impl Asks {
    /// What one request asks. `Restore`, `Dismiss` and `Stop` ask nothing
    /// of a pass: the loop serves them between steps.
    pub fn of(kind: RequestKind, args: &RequestArgs) -> Self {
        let (reconcile, discover) = match kind {
            RequestKind::Sync | RequestKind::Repair => (true, true),
            RequestKind::Publish => (args.paths.is_empty(), false),
            RequestKind::Discover => (false, true),
            RequestKind::Reconcile => (true, false),
            RequestKind::Restore | RequestKind::Dismiss | RequestKind::Stop => {
                return Self::default();
            }
        };
        Self {
            reconcile,
            discover,
            confirm_deletes: args.confirm_deletes,
            repair: kind == RequestKind::Repair,
        }
    }

    #[must_use]
    pub const fn merge(self, other: Self) -> Self {
        Self {
            reconcile: self.reconcile || other.reconcile,
            discover: self.discover || other.discover,
            confirm_deletes: self.confirm_deletes || other.confirm_deletes,
            repair: self.repair || other.repair,
        }
    }
}

/// The running pass.
#[derive(Debug)]
pub(super) struct Pass {
    /// The request rows it serves.
    pub covers: Vec<i64>,
    /// When it started, ms since the epoch.
    pub started_ms: i64,
    /// Remote call counts when the pass started (M7.1).
    pub remote_before: RemoteCounts,
    /// When a capture joined this pass while transfers were in flight: its
    /// capture start timestamp, remote counts before that step, and revisions
    /// captured (M7.1). Cleared once its head put finishes.
    pub joined_publish: Option<(i64, RemoteCounts, usize)>,
    /// The error of its last discover cycle, while no later one completed
    /// (M5.2): the requests that asked for a discover fail with it.
    pub discover_error: Option<String>,
    /// What its steps did so far.
    pub counts: PassCounts,
    work: Work,
    first: bool,
    /// Work that joined the running pass: the next step's capture.
    joined: Option<Capture>,
    /// A discover request that joined the running pass (e.g. receiver
    /// freshness during a large upload).
    joined_discover: bool,
}

impl Pass {
    pub fn start(
        reconcile: bool,
        asks: Asks,
        covers: Vec<i64>,
        started_ms: i64,
        remote_before: RemoteCounts,
    ) -> Self {
        Self {
            covers,
            started_ms,
            remote_before,
            joined_publish: None,
            discover_error: None,
            counts: PassCounts::default(),
            work: Work {
                capture: if reconcile || asks.reconcile {
                    Capture::Reconcile
                } else {
                    Capture::Hints
                },
                publish: true,
                discover: asks.discover,
                materialize: true,
                confirm_deletes: asks.confirm_deletes,
            },
            first: true,
            joined: None,
            joined_discover: false,
        }
    }

    /// New edits join the running pass, so a long transfer never holds them
    /// up: the next step captures the hints, or reconciles when `reconcile`.
    /// The requests it serves stay those of its start.
    pub fn join(&mut self, reconcile: bool) {
        let reconcile = reconcile || self.joined == Some(Capture::Reconcile);
        self.joined = Some(if reconcile {
            Capture::Reconcile
        } else {
            Capture::Hints
        });
    }

    /// A discover request arrived while this pass runs: start a discover
    /// cycle on the next step so callers such as the receiver do not wait
    /// for a long transfer or for the next scheduled poll.
    pub fn join_discover(&mut self) {
        self.joined_discover = true;
    }

    /// True until the pass's first step ran: its capture.
    pub const fn capturing(&self) -> bool {
        self.first
    }

    /// The work of the pass's next step. The first asks for everything the
    /// pass needs; later ones capture hints only and leave a started
    /// discover cycle to the engine, as `Engine::run_until_settled` does.
    pub fn next_work(&mut self) -> Work {
        if std::mem::take(&mut self.first) {
            return self.work;
        }
        Work {
            capture: self.joined.take().unwrap_or(Capture::Hints),
            discover: std::mem::take(&mut self.joined_discover),
            ..self.work
        }
    }
}

/// The work of a step outside a pass: publish and materialize are always
/// on, and `discover` starts a poll. Capture takes the hints the engine
/// raised itself, such as a path an install found changed (M4 review); the
/// runner's own hints wait in the runner for the debounce.
pub(super) const fn between_passes(discover: bool) -> Work {
    Work {
        capture: Capture::Hints,
        publish: true,
        discover,
        materialize: true,
        confirm_deletes: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RelPath;

    fn args(paths: &[&str]) -> RequestArgs {
        RequestArgs {
            paths: paths
                .iter()
                .map(|path| RelPath::new(path).unwrap())
                .collect(),
            ..RequestArgs::default()
        }
    }

    #[test]
    fn each_kind_asks_for_the_work_of_its_table_row() {
        let ask = |kind, paths: &[&str]| Asks::of(kind, &args(paths));
        let full = Asks {
            reconcile: true,
            discover: true,
            confirm_deletes: false,
            repair: false,
        };
        assert_eq!(ask(RequestKind::Sync, &[]), full);
        assert_eq!(
            ask(RequestKind::Repair, &[]),
            Asks {
                repair: true,
                ..full
            }
        );
        assert_eq!(
            ask(RequestKind::Publish, &["a.md"]),
            Asks::default(),
            "a publish of paths captures them as hints"
        );
        assert!(ask(RequestKind::Publish, &[]).reconcile);
        assert!(!ask(RequestKind::Publish, &[]).discover);
        assert!(ask(RequestKind::Discover, &[]).discover);
        assert!(!ask(RequestKind::Discover, &[]).reconcile);
        assert!(ask(RequestKind::Reconcile, &[]).reconcile);
        for kind in [
            RequestKind::Restore,
            RequestKind::Dismiss,
            RequestKind::Stop,
        ] {
            assert_eq!(ask(kind, &[]), Asks::default());
        }
        let confirmed = RequestArgs {
            confirm_deletes: true,
            ..RequestArgs::default()
        };
        assert!(Asks::of(RequestKind::Sync, &confirmed).confirm_deletes);
    }

    #[test]
    fn a_pass_asks_once_then_follows_hints() {
        let asks = Asks::of(RequestKind::Sync, &RequestArgs::default());
        let mut pass = Pass::start(false, asks, vec![1], 0, RemoteCounts::default());
        assert!(pass.capturing());
        let first = pass.next_work();
        assert_eq!(first.capture, Capture::Reconcile);
        assert!(first.discover && first.publish && first.materialize);
        assert!(!pass.capturing());
        let later = pass.next_work();
        assert_eq!(later.capture, Capture::Hints);
        assert!(!later.discover && later.publish && later.materialize);

        let between = between_passes(true);
        assert_eq!(between.capture, Capture::Hints, "the engine's own hints");
        assert!(between.discover && between.publish && between.materialize);

        let hinted = Pass::start(
            false,
            Asks::default(),
            Vec::new(),
            0,
            RemoteCounts::default(),
        )
        .next_work();
        assert_eq!(hinted.capture, Capture::Hints);
        assert!(!hinted.discover);
    }

    #[test]
    fn a_reconcile_that_joins_a_pass_runs_on_its_next_step_once() {
        let mut pass = Pass::start(false, Asks::default(), vec![7], 0, RemoteCounts::default());
        pass.next_work();
        pass.join(false);
        pass.join(true);
        pass.join(false);
        assert_eq!(pass.next_work().capture, Capture::Reconcile);
        assert_eq!(pass.next_work().capture, Capture::Hints);
        assert_eq!(pass.covers, vec![7]);
    }

    #[test]
    fn a_discover_that_joins_a_pass_runs_on_its_next_step_once() {
        let mut pass = Pass::start(false, Asks::default(), vec![7], 0, RemoteCounts::default());
        assert!(!pass.next_work().discover);
        pass.join_discover();
        assert!(pass.next_work().discover);
        assert!(!pass.next_work().discover);
        assert_eq!(pass.covers, vec![7]);
    }
}
