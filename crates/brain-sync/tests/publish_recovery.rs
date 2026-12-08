//! Publish after a crash, a lost staged blob or a rolled-back ledger, on the
//! in-memory remote (M1 milestone review). Tests wait for conditions, never
//! for time.

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use brain_sync::ledger::PendingKind;
use brain_sync::testing::MemoryRemote;
use brain_sync::{StreamId, Work, layout};
use serde_json::Value as Json;
use support::replica::{LIVENESS, Replica, T0, fetch, upload, wait_until, workspace};

fn replica(remote: &MemoryRemote, hardware: &str) -> Replica {
    Replica::new(Box::new(remote.clone()), workspace(1), hardware)
}

fn keys_under(remote: &MemoryRemote, prefix: &str) -> Vec<String> {
    remote
        .keys()
        .into_iter()
        .filter(|key| key.starts_with(prefix))
        .collect()
}

fn head(remote: &MemoryRemote, stream: &StreamId) -> Json {
    serde_json::from_slice(&fetch(remote, &layout::head(stream))).expect("a head document")
}

/// Steps `a` with segment uploads held until its first segment is placed.
/// Returns the segment's key and its local file.
fn place_one_segment(a: &mut Replica, remote: &MemoryRemote) -> (String, PathBuf) {
    a.write("a.md", "one\n", T0);
    remote.hold("logs/");
    wait_until(|| {
        a.engine.step(&Work::all()).expect("a step");
        a.engine
            .ledger()
            .outbox()
            .unwrap()
            .first()
            .is_some_and(|row| row.segment.is_some())
    });
    let key = a.engine.ledger().outbox().unwrap()[0]
        .segment
        .clone()
        .unwrap();
    let name = key.rsplit('/').next().unwrap().to_owned();
    (key, a.dir.path().join("state/outgoing").join(name))
}

/// Restarts `a` with the held segment upload lost, then syncs it.
fn restart_and_sync(a: &mut Replica, remote: &MemoryRemote) {
    a.reopen(Box::new(remote.clone()));
    remote.release("logs/");
    a.sync();
}

fn assert_published_once(a: &Replica, remote: &MemoryRemote, key: &str) {
    assert_eq!(keys_under(remote, "logs/"), vec![key.to_owned()]);
    assert_eq!(head(remote, &a.engine.ledger().stream())["last_seq"], 1);
    assert_eq!(a.engine.ledger().outbox().unwrap().len(), 0);
}

#[test]
fn publish_resumes_at_the_segment_put_after_a_restart() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let (key, _) = place_one_segment(&mut a, &remote);
    restart_and_sync(&mut a, &remote);
    assert_published_once(&a, &remote, &key);
}

#[test]
fn a_missing_segment_file_is_rebuilt_with_the_same_name_and_bytes() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let (key, file) = place_one_segment(&mut a, &remote);
    let bytes = fs::read(&file).unwrap();
    fs::remove_file(&file).unwrap();
    restart_and_sync(&mut a, &remote);
    assert_published_once(&a, &remote, &key);
    assert_eq!(fetch(&remote, &key), bytes);
}

#[test]
fn a_damaged_segment_file_is_rebuilt_before_it_is_uploaded() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let (key, file) = place_one_segment(&mut a, &remote);
    let bytes = fs::read(&file).unwrap();
    fs::write(&file, "not the segment\n").unwrap();
    restart_and_sync(&mut a, &remote);
    assert_published_once(&a, &remote, &key);
    assert_eq!(fetch(&remote, &key), bytes);
}

/// Copies every `ledger.db*` file from `from` to `to`, replacing what `to`
/// held.
fn copy_ledger(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(to).unwrap() {
        let path = entry.unwrap().path();
        if path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("ledger.db")
        {
            fs::remove_file(path).unwrap();
        }
    }
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_owned();
        if name.to_string_lossy().starts_with("ledger.db") {
            fs::copy(&path, to.join(name)).unwrap();
        }
    }
}

#[test]
fn a_rolled_back_ledger_publishes_on_a_new_stream() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    let snapshot = a.dir.path().join("snapshot");
    a.write("one.md", "one\n", T0);
    a.sync();
    a.stopped(Box::new(remote.clone()), |state| {
        copy_ledger(state, &snapshot);
    });
    a.write("two.md", "two\n", T0 + 1);
    a.sync();
    b.sync();
    let old = a.engine.ledger().stream();
    assert_eq!(head(&remote, &old)["last_seq"], 2);

    a.stopped(Box::new(remote.clone()), |state| {
        copy_ledger(&snapshot, state);
    });
    assert_eq!(a.engine.ledger().stream(), old);
    a.write("three.md", "three\n", T0 + 2);
    a.sync();
    assert_ne!(a.engine.ledger().stream(), old, "a new stream");
    assert_eq!(
        head(&remote, &old)["last_seq"],
        2,
        "the old head is untouched"
    );
    b.sync();
    a.sync();
    assert_eq!(b.read("three.md").as_deref(), Some("three\n"));
    assert_eq!(a.tree(), b.tree());
}

#[test]
fn a_head_that_goes_backwards_stops_its_stream() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    a.write("one.md", "one\n", T0);
    a.sync();
    a.write("two.md", "two\n", T0 + 1);
    a.sync();
    b.sync();
    let stream = a.engine.ledger().stream();
    let mut back = head(&remote, &stream);
    back["last_seq"] = 1.into();
    back["segments"].as_array_mut().unwrap().truncate(1);
    upload(&remote, &layout::head(&stream), back.to_string().as_bytes());
    b.sync();
    let rows = b.engine.pending().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].path, stream.to_string());
    assert_eq!(rows[0].kind, PendingKind::UnreadableRevision);
    assert!(rows[0].detail.contains("back"), "{}", rows[0].detail);
    assert_eq!(b.engine.ledger().cursor(stream).unwrap().unwrap().seq, 2);
}

/// Captures without publishing, then deletes every staged blob.
fn capture_then_lose_staged_blobs(a: &mut Replica) {
    let work = Work {
        publish: false,
        ..Work::all()
    };
    a.engine.run_until_settled(&work, LIVENESS).unwrap();
    let objects = a.dir.path().join("staging/objects");
    fs::remove_dir_all(&objects).unwrap();
    fs::create_dir_all(&objects).unwrap();
}

#[test]
fn a_lost_staged_blob_is_staged_again_from_the_workspace_file() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "hello\n", T0);
    capture_then_lose_staged_blobs(&mut a);
    let report = a.sync();
    assert_eq!(report.published, 1);
    assert_eq!(report.deferred, 0);
    assert_eq!(keys_under(&remote, "objects/").len(), 1);
}

#[test]
fn a_revision_whose_blob_is_lost_waits_while_the_rest_runs() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    a.write("a.md", "one\n", T0);
    capture_then_lose_staged_blobs(&mut a);
    a.write("a.md", "two\n", T0 + 5);
    b.write("b.md", "from b\n", T0);
    b.sync();

    let report = a.sync();
    assert_eq!(report.published, 0);
    assert_eq!(report.deferred, 2, "the lost revision and the one after it");
    assert_eq!(a.read("b.md").as_deref(), Some("from b\n"));
    assert_eq!(keys_under(&remote, "logs/").len(), 1, "only B's segment");
}
