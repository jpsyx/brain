//! Two-replica scenarios that run on any transport. `remote` makes the remote
//! of one replica, named by its hardware id; every remote it makes must reach
//! the same store.

use brain_sync::remote::Remote;
use brain_sync::testing::file;
use brain_sync::{Capture, Work};

use super::recording::Recording;
use super::replica::{Replica, T0, workspace};

/// Discover and materialize, with no capture and no publish.
pub const PULL: Work = Work {
    capture: Capture::None,
    publish: false,
    discover: true,
    materialize: true,
    confirm_deletes: false,
};

/// How many candidates the replica's ledger holds for the file at `path`.
#[must_use]
pub fn candidates(replica: &Replica, path: &str) -> usize {
    replica
        .engine
        .ledger()
        .candidates(&file(path))
        .expect("read the candidates")
        .len()
}

/// The greatest number of candidates any target has on the replica.
#[must_use]
pub fn most_candidates(replica: &Replica) -> usize {
    replica
        .engine
        .ledger()
        .all_candidates()
        .expect("read every candidate")
        .values()
        .map(Vec::len)
        .max()
        .unwrap_or_default()
}

/// A writes `a.md`, B writes `b.md`, both sync twice: both trees hold both.
pub fn disjoint_edits(mut remote: impl FnMut(&str) -> Box<dyn Remote>) {
    let mut a = Replica::new(remote("hw-a"), workspace(1), "hw-a");
    let mut b = Replica::new(remote("hw-b"), workspace(1), "hw-b");
    a.write("a.md", "from a\n", T0);
    b.write("b.md", "from b\n", T0 + 1);
    for _ in 0..2 {
        a.sync();
        b.sync();
    }
    assert_eq!(a.tree(), b.tree());
    assert_eq!(a.read("a.md").as_deref(), Some("from a\n"));
    assert_eq!(a.read("b.md").as_deref(), Some("from b\n"));
}

/// R1 of design 4.2: upload B, save C, pull. C observed B, so C stays.
pub fn r1(mut remote: impl FnMut(&str) -> Box<dyn Remote>) {
    let mut a = Replica::new(remote("hw-a"), workspace(1), "hw-a");
    let mut b = Replica::new(remote("hw-b"), workspace(1), "hw-b");
    a.write("a.md", "version B\n", T0);
    a.sync();
    a.write("a.md", "version C\n", T0 + 1_000);
    a.engine
        .run_until_settled(&PULL, super::replica::LIVENESS)
        .expect("the pull settles");
    assert_eq!(a.read("a.md").as_deref(), Some("version C\n"));

    a.sync();
    b.sync();
    for replica in [&a, &b] {
        assert_eq!(replica.read("a.md").as_deref(), Some("version C\n"));
        assert_eq!(candidates(replica, "a.md"), 1, "no conflict");
    }
}

/// The 20 files of the join scenarios.
#[must_use]
pub fn join_tree() -> Vec<(String, String)> {
    (0..20)
        .map(|n| (format!("dir{}/note{n}.md", n % 4), format!("note {n}\n")))
        .collect()
}

/// Appendix C: B joins with a tree byte-identical to A's, written at other
/// times. B adopts everything: no revision, no blob download, no conflict.
pub fn join_identical(mut remote: impl FnMut(&str) -> Box<dyn Remote>) {
    let mut a = Replica::new(remote("hw-a"), workspace(1), "hw-a");
    for (path, content) in join_tree() {
        a.write(&path, &content, T0);
    }
    a.sync();

    let (recording, gets) = Recording::new(remote("hw-b"));
    let mut b = Replica::new(Box::new(recording), workspace(1), "hw-b");
    for (path, content) in join_tree() {
        b.write(&path, &content, T0 + 60_000);
    }
    let report = b.sync();
    assert_eq!(report.captured, 0);
    assert_eq!(report.published, 0);
    assert!(report.applied.is_empty(), "{:?}", report.applied);
    assert_eq!(gets.under("objects/"), 0, "no blob downloaded");
    assert_eq!(most_candidates(&b), 1);
    assert_eq!(b.tree(), a.tree());
}
