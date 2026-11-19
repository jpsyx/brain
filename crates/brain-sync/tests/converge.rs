//! Convergence, R1 and join on the in-memory remote (plan unit M1.7, design
//! 4.2, 5 and Appendix C). Tests wait for conditions, never for time.

mod support;

use brain_sync::remote::Remote;
use brain_sync::testing::MemoryRemote;
use support::replica::{NOW_MS, Replica, T0, workspace};
use support::scenarios::{self, candidates, join_tree};

fn replica(remote: &MemoryRemote, hardware: &str) -> Replica {
    Replica::new(Box::new(remote.clone()), workspace(1), hardware)
}

/// A remote maker whose remotes all share `remote`'s store.
fn shared(remote: &MemoryRemote) -> impl FnMut(&str) -> Box<dyn Remote> + '_ {
    |_| Box::new(remote.clone())
}

#[test]
fn two_replicas_converge_on_disjoint_edits() {
    scenarios::disjoint_edits(shared(&MemoryRemote::new()));
}

#[test]
fn r1_a_later_local_edit_survives_its_own_earlier_upload() {
    scenarios::r1(shared(&MemoryRemote::new()));
}

/// A and B edit `a.md` from a common version without seeing each other's
/// edit, B's later, then both sync twice.
fn concurrent_edits(remote: &MemoryRemote) -> (Replica, Replica) {
    let mut a = replica(remote, "hw-a");
    let mut b = replica(remote, "hw-b");
    a.write("a.md", "common\n", T0);
    a.sync();
    b.sync();
    a.write("a.md", "from a\n", T0 + 1_000);
    b.write("a.md", "from b\n", T0 + 2_000);
    for _ in 0..2 {
        a.sync();
        b.sync();
    }
    (a, b)
}

#[test]
fn concurrent_edits_converge_to_the_newer_one() {
    let remote = MemoryRemote::new();
    let (a, b) = concurrent_edits(&remote);
    for replica in [&a, &b] {
        assert_eq!(replica.read("a.md").as_deref(), Some("from b\n"));
        assert_eq!(replica.mtime_ms("a.md"), T0 + 2_000);
        assert_eq!(candidates(replica, "a.md"), 2);
    }
}

#[test]
fn an_edit_after_resolution_collapses_the_conflict() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = concurrent_edits(&remote);
    a.write("a.md", "settled\n", T0 + 3_000);
    a.sync();
    b.sync();
    for replica in [&a, &b] {
        assert_eq!(replica.read("a.md").as_deref(), Some("settled\n"));
        assert_eq!(candidates(replica, "a.md"), 1);
    }
}

#[test]
fn joining_with_an_identical_tree_adopts_everything() {
    scenarios::join_identical(shared(&MemoryRemote::new()));
}

/// One differing file each way: `x.md` is newer on A, `y.md` newer on B.
#[test]
fn joining_with_a_different_file_keeps_the_newer() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    for (path, content) in join_tree() {
        a.write(&path, &content, T0);
    }
    a.write("x.md", "x from a\n", T0 + 10_000);
    a.write("y.md", "y from a\n", T0);
    a.sync();

    let mut b = replica(&remote, "hw-b");
    for (path, content) in join_tree() {
        b.write(&path, &content, T0 + 60_000);
    }
    b.write("x.md", "x from b\n", T0);
    b.write("y.md", "y from b\n", T0 + 10_000);
    b.sync();
    a.sync();

    assert_eq!(a.tree(), b.tree());
    for replica in [&a, &b] {
        assert_eq!(replica.read("x.md").as_deref(), Some("x from a\n"));
        assert_eq!(replica.read("y.md").as_deref(), Some("y from b\n"));
        assert_eq!(candidates(replica, "x.md"), 2, "the older x is kept");
        assert_eq!(candidates(replica, "y.md"), 2, "the older y is kept");
        assert_eq!(candidates(replica, "dir0/note0.md"), 1);
    }
}

#[test]
fn three_replicas_converge_after_interleaved_edits() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    let mut c = replica(&remote, "hw-c");
    a.write("x.md", "x0\n", T0);
    a.write("y.md", "y0\n", T0);
    a.write("dir/z.md", "z0\n", T0);
    a.sync();
    b.sync();
    c.sync();

    b.write("x.md", "x from b\n", T0 + 2_000);
    b.write("w.md", "w from b\n", T0 + 2_000);
    c.delete("y.md");
    c.write("dir/z.md", "z from c\n", T0 + 3_000);
    // A's edit is older than B's; A's delete is detected now, after C's edit.
    a.write("x.md", "x from a\n", T0 + 1_000);
    a.delete("dir/z.md");

    for _ in 0..2 {
        b.sync();
        c.sync();
        a.sync();
    }
    assert_eq!(a.tree(), b.tree());
    assert_eq!(a.tree(), c.tree());
    let paths: Vec<String> = a.tree().into_keys().collect();
    assert_eq!(paths, ["w.md", "x.md"]);
    assert_eq!(a.read("x.md").as_deref(), Some("x from b\n"));
    assert!(!c.root().join("dir").exists());
}

/// A creates `f.md` and deletes it (detected at `NOW_MS`). B then joins
/// holding its own copy of `f.md`, written at `mtime_ms`.
fn join_against_a_deletion(b_now: i64, content: &str, mtime_ms: i64) -> (Replica, Replica) {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("f.md", "v1\n", T0);
    a.sync();
    a.delete("f.md");
    a.sync();

    let mut b = replica(&remote, "hw-b");
    b.clock.set(b_now);
    b.write("f.md", content, mtime_ms);
    b.sync();
    a.sync();
    b.sync();
    (a, b)
}

#[test]
fn joining_with_an_older_copy_of_a_deleted_file_does_not_resurrect_it() {
    let (a, b) = join_against_a_deletion(NOW_MS, "old copy\n", T0 + 500);
    for replica in [&a, &b] {
        assert_eq!(replica.read("f.md"), None, "the newer deletion wins");
        assert_eq!(candidates(replica, "f.md"), 2, "the old copy is kept");
    }
}

#[test]
fn joining_with_a_newer_copy_of_a_deleted_file_keeps_it() {
    let (a, b) = join_against_a_deletion(NOW_MS + 60_000, "new copy\n", NOW_MS + 30_000);
    for replica in [&a, &b] {
        assert_eq!(replica.read("f.md").as_deref(), Some("new copy\n"));
        assert_eq!(candidates(replica, "f.md"), 2, "the deletion is kept");
    }
}
