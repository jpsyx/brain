//! Publish after a crash, a lost staged blob or a rolled-back ledger, on the
//! in-memory remote (M1 milestone review). Tests wait for conditions, never
//! for time.

mod support;

use std::fs;
use std::path::PathBuf;

use brain_sync::testing::MemoryRemote;
use brain_sync::{StreamId, Work, layout};
use serde_json::Value as Json;
use support::replica::{Replica, T0, fetch, wait_until, workspace};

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
    assert!(a.engine.ledger().outbox().unwrap().is_empty());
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
