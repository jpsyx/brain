//! Test support shared by the crate's unit tests and its integration tests.

pub mod clock;
pub mod line_table;
pub mod memory;
pub mod oracle;
pub mod rng;
pub mod sim;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use crate::model::{Mutation, RelPath, ReplicaId, Revision, RevisionId, Target, Value, seal};

pub use clock::ManualClock;
pub use line_table::LineTable;
pub use memory::{Counts, MemoryRemote};
pub use rng::Rng;

/// A callback given a workspace path.
pub type PathHook = Box<dyn FnMut(&Path) + Send>;

/// Where a test can make a step stop as if the process died there (plan M2,
/// "Test hooks"). A point after a transfer is reached when the job is done
/// and before the ledger records it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrashPoint {
    /// Capture: a blob is staged, the ledger has no row for it yet.
    AfterStage,
    /// Capture: a local revision is recorded, the index entries of its
    /// paths are not updated yet.
    AfterLocalRevision,
    /// Publish: a blob upload is done, the ledger does not know it is remote.
    AfterBlobPut,
    /// Publish: outbox revisions are placed, no segment is written yet.
    AfterPlace,
    /// Publish: a segment upload is done, the ledger does not know it.
    AfterSegmentPut,
    /// Publish: the head upload is done, the outbox is not completed yet.
    AfterHeadPut,
    /// Discover: a segment and its cursor are committed, the downloaded file
    /// is still in `incoming/`.
    AfterSegmentInsert,
    /// Materialize: a blob download is done, it is not verified or staged.
    AfterBlobGet,
    /// Install: the apply journal row is committed, nothing is swapped yet.
    AfterApplyJournal,
    /// Install: the swap happened, the ledger does not know it yet.
    AfterSwap,
    /// Install: the ledger committed, the displaced file is still there.
    AfterApplyCommit,
    /// Document write (M3.2): the adapter wrote the file, the ledger does
    /// not know it yet. Not in [`CrashPoint::ALL`]: only a document meets it.
    AfterTableWrite,
}

impl CrashPoint {
    /// Every point a file change meets, in order, on its way from one
    /// replica to another.
    pub const ALL: [Self; 11] = [
        Self::AfterStage,
        Self::AfterLocalRevision,
        Self::AfterBlobPut,
        Self::AfterPlace,
        Self::AfterSegmentPut,
        Self::AfterHeadPut,
        Self::AfterSegmentInsert,
        Self::AfterBlobGet,
        Self::AfterApplyJournal,
        Self::AfterSwap,
        Self::AfterApplyCommit,
    ];
}

/// The error a step returns at a [`CrashPoint`], with no cleanup done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crashed(pub CrashPoint);

impl fmt::Display for Crashed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "test crash at {:?}", self.0)
    }
}

impl std::error::Error for Crashed {}

/// Callbacks that let a test act in the middle of an engine step (plan M2,
/// "Test hooks"). Later units add their points.
#[derive(Default)]
pub struct Hooks {
    /// Runs on the workspace file after capture cloned it and before it
    /// checks that the file did not change meanwhile.
    pub after_clone: Option<PathHook>,
    /// The step returns `Err(Crashed)` the first time it reaches this point.
    pub crash_at: Option<CrashPoint>,
    /// Runs on the target path between install revalidation and the swap.
    pub after_revalidate: Option<PathHook>,
    /// Every swap reports that the filesystem does not support it.
    pub swap_unsupported: bool,
    /// Counts the outbox blobs the upload scan examines.
    pub blobs_examined: Option<Arc<AtomicUsize>>,
    /// Counts the placements the publish pump runs, each of which reads
    /// every outbox revision (M7.6 B5).
    pub placements: Option<Arc<AtomicUsize>>,
    /// Counts the dirty targets resolve looks at.
    pub targets_resolved: Option<Arc<AtomicUsize>>,
    /// Raised to the most segment names one listing of a stream's log kept
    /// (M7.5).
    pub listing_kept: Option<Arc<AtomicUsize>>,
    /// Replaces `CATCH_UP_SLICE` (M7.6 B9).
    pub catch_up_slice: Option<usize>,
    /// Replaces `CATCH_UP_WINDOW` (M7.6 B10).
    pub catch_up_window: Option<usize>,
    /// Every step polls every running job, whatever time passed since the
    /// last poll, so a seeded run repeats exactly (M3.5).
    pub unpaced_polls: bool,
}

impl Hooks {
    /// `Err(Crashed)` the first time `point` is reached, when a test asked
    /// for a crash there.
    pub(crate) fn crash(&mut self, point: CrashPoint) -> Result<(), Crashed> {
        if self.crash_at == Some(point) {
            self.crash_at = None;
            return Err(Crashed(point));
        }
        Ok(())
    }
}

/// A fixed replica id whose last byte is `n`, so replicas sort by `n`.
#[must_use]
pub fn replica(n: u8) -> ReplicaId {
    let mut bytes = [0x11_u8; 16];
    bytes[6] = 0x41;
    bytes[8] = 0x81;
    bytes[15] = n;
    ReplicaId(uuid::Uuid::from_bytes(bytes))
}

/// A file target. Panics on an invalid path.
#[must_use]
pub fn file(path: &str) -> Target {
    Target::File(RelPath::new(path).expect("a valid test path"))
}

/// A mutation with no extra keys and no modification time.
#[must_use]
pub fn edit(target: Target, value: Value, observed: &[RevisionId], at: i64) -> Mutation {
    Mutation {
        target,
        value,
        observed: observed.iter().copied().collect::<BTreeSet<_>>(),
        at,
        mtime_ms: None,
        ext: BTreeMap::new(),
    }
}

/// A sealed revision by actor `member`, captured at `at`.
#[must_use]
pub fn revision(replica: ReplicaId, at: i64, mutations: Vec<Mutation>) -> Revision {
    seal(replica, "member", at, mutations).expect("test revisions always seal")
}

/// Every ordering of `items`.
#[must_use]
pub fn permutations<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    let mut out = Vec::new();
    for index in 0..items.len() {
        let mut rest = items.to_vec();
        let head = rest.remove(index);
        for mut tail in permutations(&rest) {
            tail.insert(0, head.clone());
            out.push(tail);
        }
    }
    out
}
