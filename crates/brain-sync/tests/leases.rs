//! Editor protection (plan unit M5.8, design 4.9): a path with a live lease
//! is never installed over. Its incoming change waits as a `protected` row
//! while capture and publish go on, and resolves once the lease ends.
//! Process leases are judged by a fake probe. Tests wait for conditions,
//! never for time.

mod support;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use brain_sync::RelPath;
use brain_sync::client::{RequestArgs, RequestKind, hold_open};
use brain_sync::lease::{self, LeaseOwner, ProcessProbe};
use brain_sync::ledger::{PendingKind, PendingRow};
use brain_sync::runner::{ExitReason, RunOptions};
use brain_sync::testing::MemoryRemote;
use support::replica::{Replica, T0, wait_until, workspace};
use support::runner::{Space, options};
use support::scenarios::candidates;
use support::tables::{TABLE, base, plain, table};

/// The process start times the fake probe reports, by process ID. A process
/// that is not in the map is gone.
#[derive(Clone, Default)]
struct FakeProbe(Arc<Mutex<BTreeMap<u32, String>>>);

impl FakeProbe {
    fn set(&self, pid: u32, started: &str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(pid, started.to_owned());
    }

    fn end(&self, pid: u32) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&pid);
    }
}

impl ProcessProbe for FakeProbe {
    fn started(&self, pid: u32) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&pid)
            .cloned()
    }
}

const EDITOR: u32 = 4_242;
const STARTED: &str = "Tue Nov 24 10:00:00 2026";

fn rel(path: &str) -> RelPath {
    RelPath::new(path).expect("a valid test path")
}

fn state(replica: &Replica) -> PathBuf {
    replica.dir.path().join("state")
}

fn editor() -> LeaseOwner {
    LeaseOwner::Process {
        pid: EDITOR,
        started: STARTED.to_owned(),
    }
}

fn protect(replica: &Replica, path: &str, owner: &LeaseOwner) {
    lease::protect(&state(replica), &rel(path), owner).expect("protect the path");
}

fn rows(replica: &Replica) -> Vec<(String, PendingKind)> {
    replica
        .engine
        .pending()
        .expect("read the pending rows")
        .into_iter()
        .map(|PendingRow { path, kind, .. }| (path, kind))
        .collect()
}

fn protected(replica: &Replica) -> Vec<String> {
    rows(replica)
        .into_iter()
        .filter(|(_, kind)| *kind == PendingKind::Protected)
        .map(|(path, _)| path)
        .collect()
}

/// A and B both hold `a.md` as `old`; B's engine judges process leases with
/// `probe`.
fn shared(remote: &MemoryRemote, probe: &FakeProbe) -> (Replica, Replica) {
    let mut a = Replica::new(Box::new(remote.clone()), workspace(1), "hw-a");
    let mut b = Replica::new(Box::new(remote.clone()), workspace(1), "hw-b");
    b.engine.set_probe(Box::new(probe.clone()));
    a.write("a.md", "old\n", T0);
    a.sync();
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("old\n"));
    (a, b)
}

/// A publishes `content` to `a.md`, saved at `at`.
fn incoming(a: &mut Replica, content: &str, at: i64) {
    a.write("a.md", content, at);
    a.sync();
}

#[test]
fn a_protected_path_is_not_replaced() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = shared(&remote, &FakeProbe::default());
    protect(&b, "a.md", &LeaseOwner::Manual);
    incoming(&mut a, "new\n", T0 + 1_000);

    b.sync();

    assert_eq!(b.read("a.md").as_deref(), Some("old\n"));
    assert_eq!(protected(&b), vec!["a.md".to_owned()]);
    assert_eq!(
        lease::leases(&state(&b)).expect("read the leases"),
        vec![(rel("a.md"), LeaseOwner::Manual)]
    );
}

#[test]
fn ending_a_lease_captures_the_save_and_resolves() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = shared(&remote, &FakeProbe::default());
    protect(&b, "a.md", &LeaseOwner::Manual);
    incoming(&mut a, "theirs\n", T0 + 2_000);
    b.sync();
    // Saved in the editor while the lease held, before the incoming edit.
    b.write("a.md", "mine\n", T0 + 1_000);

    assert_eq!(
        lease::unprotect(&state(&b), &rel("a.md")).expect("unprotect"),
        1
    );
    let ended = b.engine.check_leases().expect("check the leases");
    b.sync();

    assert_eq!(ended, vec![rel("a.md")]);
    assert_eq!(b.read("a.md").as_deref(), Some("theirs\n"));
    assert_eq!(
        candidates(&b, "a.md"),
        2,
        "the save is a restorable candidate"
    );
    assert!(protected(&b).is_empty(), "{:?}", rows(&b));
    a.sync();
    assert_eq!(a.read("a.md").as_deref(), Some("theirs\n"));
    assert_eq!(candidates(&a, "a.md"), 2);
}

#[test]
fn a_process_lease_ends_when_the_process_is_gone() {
    let remote = MemoryRemote::new();
    let probe = FakeProbe::default();
    probe.set(EDITOR, STARTED);
    let (mut a, mut b) = shared(&remote, &probe);
    protect(&b, "a.md", &editor());
    incoming(&mut a, "new\n", T0 + 1_000);
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("old\n"));

    probe.end(EDITOR);
    let ended = b.engine.check_leases().expect("check the leases");
    b.sync();

    assert_eq!(ended, vec![rel("a.md")]);
    assert!(lease::leases(&state(&b)).expect("leases").is_empty());
    assert_eq!(b.read("a.md").as_deref(), Some("new\n"));
    assert!(protected(&b).is_empty(), "{:?}", rows(&b));
}

#[test]
fn a_recycled_process_id_does_not_keep_a_lease_alive() {
    let remote = MemoryRemote::new();
    let probe = FakeProbe::default();
    // Another process now has the editor's ID.
    probe.set(EDITOR, "Wed Nov 25 09:00:00 2026");
    let (mut a, mut b) = shared(&remote, &probe);
    protect(&b, "a.md", &editor());
    incoming(&mut a, "new\n", T0 + 1_000);

    b.sync();

    assert_eq!(b.read("a.md").as_deref(), Some("new\n"));
    assert!(lease::leases(&state(&b)).expect("leases").is_empty());
}

#[test]
fn a_lease_does_not_delay_capture_or_publish() {
    let remote = MemoryRemote::new();
    let probe = FakeProbe::default();
    probe.set(EDITOR, STARTED);
    let (mut a, mut b) = shared(&remote, &probe);
    protect(&b, "a.md", &editor());

    b.write("a.md", "saved in the editor\n", T0 + 1_000);
    let report = b.sync();
    a.sync();

    assert_eq!(report.captured, 1);
    assert_eq!(report.published, 1);
    assert_eq!(a.read("a.md").as_deref(), Some("saved in the editor\n"));
}

#[test]
fn a_protected_table_is_not_rewritten() {
    let remote = MemoryRemote::new();
    let mut a = plain(&remote, "hw-a");
    let mut b = plain(&remote, "hw-b");
    a.write(TABLE, &base(), T0);
    a.sync();
    b.sync();
    protect(&b, TABLE, &LeaseOwner::Manual);
    let edited = table(&[
        ("r1", "", ""),
        ("r1", "code", "x"),
        ("r1", "name", "gamma"),
        ("r2", "", ""),
        ("r2", "name", "beta"),
    ]);
    a.write(TABLE, &edited, T0 + 1_000);
    a.sync();

    b.sync();

    assert_eq!(b.read(TABLE).as_deref(), Some(base().as_str()));
    assert_eq!(protected(&b), vec![TABLE.to_owned()]);

    lease::unprotect(&state(&b), &rel(TABLE)).expect("unprotect");
    b.engine.check_leases().expect("check the leases");
    b.sync();
    assert_eq!(b.read(TABLE).as_deref(), Some(edited.as_str()));
    assert!(protected(&b).is_empty(), "{:?}", rows(&b));
}

#[test]
fn the_runner_ends_a_lease_whose_process_is_gone() {
    let remote = MemoryRemote::new();
    let space = Space::new();
    let mut a = Replica::new(Box::new(remote.clone()), workspace(4), "hw-a");
    a.write("a.md", "old\n", T0);
    a.sync();
    let probe = FakeProbe::default();
    probe.set(EDITOR, STARTED);
    let mut engine = space.engine(&remote);
    engine.set_probe(Box::new(probe.clone()));
    let _frontend = hold_open(space.state()).expect("hold the runner open");
    let running = space.start_with(
        engine,
        RunOptions {
            idle_exit: std::time::Duration::from_secs(60),
            ..options()
        },
    );
    let id = space.enqueue(RequestKind::Sync, &RequestArgs::default());
    space.wait_done(id);
    assert_eq!(
        std::fs::read_to_string(space.path("a.md")).ok().as_deref(),
        Some("old\n")
    );
    lease::protect(space.state(), &rel("a.md"), &editor()).expect("protect");
    a.write("a.md", "new\n", T0 + 1_000);
    a.sync();
    let id = space.enqueue(RequestKind::Discover, &RequestArgs::default());
    space.wait_done(id);
    assert_eq!(
        std::fs::read_to_string(space.path("a.md")).ok().as_deref(),
        Some("old\n")
    );

    // No request and no hint: the runner's own check finds the editor gone.
    probe.end(EDITOR);
    wait_until(|| std::fs::read_to_string(space.path("a.md")).ok().as_deref() == Some("new\n"));

    assert!(lease::leases(space.state()).expect("leases").is_empty());
    running
        .stop
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(running.join().expect("the runner"), ExitReason::Signal);
}

#[test]
fn owners_round_trip_through_their_stored_text() {
    for owner in [
        LeaseOwner::Manual,
        editor(),
        LeaseOwner::Process {
            pid: 1,
            started: "a:b:c".to_owned(),
        },
    ] {
        assert_eq!(LeaseOwner::parse(&owner.to_text()), Some(owner.clone()));
    }
    assert_eq!(LeaseOwner::Manual.to_text(), "manual");
    assert_eq!(editor().to_text(), format!("pid:{EDITOR}:{STARTED}"));
    assert_eq!(LeaseOwner::parse("pid:x:y"), None);
    assert_eq!(LeaseOwner::parse("other"), None);
}

#[test]
fn unprotect_removes_only_manual_leases() {
    let dir = tempfile::tempdir().expect("a state directory");
    lease::protect(dir.path(), &rel("a.md"), &LeaseOwner::Manual).expect("manual");
    lease::protect(dir.path(), &rel("a.md"), &editor()).expect("process");
    // Protecting twice is one lease.
    lease::protect(dir.path(), &rel("a.md"), &LeaseOwner::Manual).expect("again");

    assert_eq!(
        lease::unprotect(dir.path(), &rel("a.md")).expect("unprotect"),
        1
    );
    assert_eq!(
        lease::leases(dir.path()).expect("leases"),
        vec![(rel("a.md"), editor())]
    );
    assert_eq!(lease::unprotect(dir.path(), &rel("b.md")).expect("none"), 0);
}

#[test]
fn status_lists_a_lease_made_before_any_engine_opened() {
    let dir = tempfile::tempdir().expect("a state directory");
    lease::protect(dir.path(), &rel("a.md"), &LeaseOwner::Manual).expect("protect");

    let status = brain_sync::client::status(dir.path()).expect("the status");

    assert!(!status.prepared);
    assert_eq!(status.leases, vec![(rel("a.md"), LeaseOwner::Manual)]);
}

#[test]
fn status_lists_the_leases() {
    let replica = Replica::new(Box::new(MemoryRemote::new()), workspace(1), "hw-a");
    protect(&replica, "notes/a.md", &editor());

    let status = brain_sync::client::status(&state(&replica)).expect("the status");

    assert_eq!(status.leases, vec![(rel("notes/a.md"), editor())]);
}
