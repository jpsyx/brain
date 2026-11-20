//! Joining a large workspace costs what it moves (M2 review): blobs are
//! downloaded in batches, and each target is resolved a bounded number of
//! times, not once per step. Untimed: the test counts jobs and resolves; the
//! opt-in harness (`tests/scale.rs`, `join_*`) times it.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use brain_sync::testing::{Hooks, MemoryRemote};
use support::recording::Recording;
use support::replica::{Replica, T0, workspace};

const FILES: usize = 1_200;
/// A small download batch holds at most this many blobs.
const BATCH: usize = 500;

#[test]
fn joining_downloads_in_batches_and_resolves_each_target_a_few_times() {
    let remote = MemoryRemote::new();
    let mut a = Replica::new(Box::new(remote.clone()), workspace(1), "hw-a");
    for k in 0..FILES {
        a.write(&format!("d{}/n{k}.md", k % 7), &format!("note {k}\n"), T0);
    }
    a.sync();

    let (recording, gets) = Recording::new(Box::new(remote));
    let mut b = Replica::new(Box::new(recording), workspace(1), "hw-b");
    let resolved = Arc::new(AtomicUsize::new(0));
    b.engine.set_test_hooks(Hooks {
        targets_resolved: Some(Arc::clone(&resolved)),
        ..Hooks::default()
    });
    let report = b.sync();
    assert_eq!(report.applied.len(), FILES);
    assert_eq!(b.tree(), a.tree());
    assert_eq!(gets.under("objects/"), FILES, "each blob once");
    let jobs = gets.jobs_under("objects/");
    assert!(jobs <= FILES.div_ceil(BATCH), "{jobs} download jobs");
    let looked = resolved.load(Ordering::SeqCst);
    assert!(looked <= 4 * FILES, "{looked} resolves of {FILES} targets");
}
