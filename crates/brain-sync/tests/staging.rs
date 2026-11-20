//! The staging directory does not grow (M2 review): a staged blob is kept
//! only while an upload or an install still needs it. Tests wait for
//! conditions, never for time.

mod support;

use std::fs;
use std::path::Path;

use brain_sync::testing::{CrashPoint, Hooks, MemoryRemote};
use brain_sync::{Capture, Work};
use support::replica::{LIVENESS, Replica, T0, workspace};

fn replica(remote: &MemoryRemote, hardware: &str) -> Replica {
    Replica::new(Box::new(remote.clone()), workspace(1), hardware)
}

/// The files under `<staging>/objects/`.
fn staged(replica: &Replica) -> usize {
    count(&replica.dir.path().join("staging/objects"))
}

fn count(dir: &Path) -> usize {
    fs::read_dir(dir).map_or(0, |entries| {
        entries
            .map(|entry| entry.expect("a staging entry").path())
            .map(|path| if path.is_dir() { count(&path) } else { 1 })
            .sum()
    })
}

#[test]
fn downloaded_blobs_are_unstaged_once_installed() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    for round in 0..5 {
        for k in 0..20 {
            let at = T0 + i64::from(round) * 1_000;
            a.write(&format!("n{k}.md"), &format!("{round} {k}\n"), at);
        }
        a.sync();
        b.sync();
    }
    assert_eq!(b.tree(), a.tree());
    assert_eq!(staged(&a), 0);
    assert_eq!(staged(&b), 0);
}

#[test]
fn a_rehashed_unchanged_file_leaves_nothing_staged() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "same\n", T0);
    a.sync();
    assert_eq!(staged(&a), 0);
    a.write("a.md", "same\n", T0 + 1_000);
    let report = a.sync();
    assert_eq!((report.hashed, report.captured), (1, 0));
    assert_eq!(staged(&a), 0);
}

#[test]
fn an_adopted_file_leaves_nothing_staged() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "one\n", T0);
    a.sync();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    a.write("a.md", "two\n", T0 + 1_000);
    a.sync();

    let discover = Work {
        capture: Capture::None,
        materialize: false,
        ..Work::all()
    };
    b.engine.run_until_settled(&discover, LIVENESS).unwrap();
    b.write("a.md", "two\n", T0 + 2_000);
    let report = b.sync();
    assert_eq!(report.captured, 0, "adopted, not a new revision");
    assert_eq!(b.read("a.md").as_deref(), Some("two\n"));
    assert_eq!(staged(&b), 0);
}

#[test]
fn a_blob_nothing_needs_is_removed_at_open() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "same\n", T0);
    a.sync();
    a.write("a.md", "same\n", T0 + 1_000);
    a.engine.set_test_hooks(Hooks {
        crash_at: Some(CrashPoint::AfterStage),
        ..Hooks::default()
    });
    assert!(a.try_sync().is_err(), "crashed after staging");
    assert_eq!(staged(&a), 1);

    a.reopen(Box::new(remote));
    assert_eq!(staged(&a), 0);
    a.sync();
    assert_eq!(staged(&a), 0);
}
