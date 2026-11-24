//! Installs finished by recovery are reported as applied (plan unit M5.6
//! review): Brain re-renders skills from the applied paths, so an install a
//! crash interrupted must reach `on_applied` once it is finished. Tests wait
//! for conditions, never for time.

mod support;

use std::sync::{Arc, Mutex};

use brain_sync::RelPath;
use brain_sync::testing::{CrashPoint, Crashed, Hooks, MemoryRemote};
use support::replica::{Replica, T0, workspace};

fn replica(remote: &MemoryRemote, hardware: &str) -> Replica {
    Replica::new(Box::new(remote.clone()), workspace(1), hardware)
}

/// B crashed right after it swapped A's new `a.md` into place.
fn crashed_after_swap(remote: &MemoryRemote) -> Replica {
    let mut a = replica(remote, "hw-a");
    let mut b = replica(remote, "hw-b");
    a.write("a.md", "old\n", T0);
    a.sync();
    b.sync();
    a.write("a.md", "new\n", T0 + 1_000);
    a.sync();
    b.engine.set_test_hooks(Hooks {
        crash_at: Some(CrashPoint::AfterSwap),
        ..Hooks::default()
    });
    let error = b.try_sync().expect_err("the step crashes");
    assert!(error.downcast_ref::<Crashed>().is_some(), "{error:#}");
    b
}

fn recording(replica: &mut Replica) -> Arc<Mutex<Vec<String>>> {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let calls = Arc::clone(&seen);
    replica
        .engine
        .on_applied(Box::new(move |paths: &[RelPath]| {
            calls
                .lock()
                .unwrap()
                .extend(paths.iter().map(|path| path.as_str().to_owned()));
        }));
    seen
}

#[test]
fn an_install_finished_at_open_is_reported_by_the_next_step() {
    let remote = MemoryRemote::new();
    let mut b = crashed_after_swap(&remote);
    b.reopen(Box::new(remote));
    let seen = recording(&mut b);
    let report = b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("new\n"));
    assert!(
        seen.lock().unwrap().iter().any(|path| path == "a.md"),
        "{:?}",
        seen.lock().unwrap()
    );
    assert!(report.applied.iter().any(|path| path.as_str() == "a.md"));
}

#[test]
fn an_install_finished_by_a_later_step_is_reported_by_it() {
    let remote = MemoryRemote::new();
    let mut b = crashed_after_swap(&remote);
    b.engine.set_test_hooks(Hooks::default());
    let seen = recording(&mut b);
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("new\n"));
    assert!(
        seen.lock().unwrap().iter().any(|path| path == "a.md"),
        "{:?}",
        seen.lock().unwrap()
    );
}
