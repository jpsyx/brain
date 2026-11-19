//! Test support shared by the crate's unit tests and its integration tests.

pub mod clock;
pub mod memory;
pub mod oracle;
pub mod rng;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::model::{Mutation, RelPath, ReplicaId, Revision, RevisionId, Target, Value, seal};

pub use clock::ManualClock;
pub use memory::{Counts, MemoryRemote};
pub use rng::Rng;

/// A callback given a workspace path.
pub type PathHook = Box<dyn FnMut(&Path) + Send>;

/// Callbacks that let a test act in the middle of an engine step (plan M2,
/// "Test hooks"). Later units add their points.
#[derive(Default)]
pub struct Hooks {
    /// Runs on the workspace file after capture cloned it and before it
    /// checks that the file did not change meanwhile.
    pub after_clone: Option<PathHook>,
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
