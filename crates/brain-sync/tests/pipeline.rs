//! The five pumps behind `Engine::step`, on the in-memory remote (plan unit
//! M1.6). Tests wait for conditions, never for time.

mod support;

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use brain_sync::model::decode_line;
use brain_sync::testing::{Hooks, MemoryRemote};
use brain_sync::{Capture, Engine, RelPath, Revision, StreamId, Work, layout};
use serde_json::Value as Json;
use support::replica::{Replica, T0, config, fetch, upload, wait_until, workspace};
use support::slots;

/// The SHA-256 of `hello\n`.
const HELLO: &str = "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03";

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

/// The revisions of one segment, in line order.
fn segment_revisions(remote: &MemoryRemote, key: &str) -> Vec<Revision> {
    String::from_utf8(fetch(remote, key))
        .expect("a UTF-8 segment")
        .lines()
        .map(|line| decode_line(line).expect("a valid line").0)
        .collect()
}

#[test]
fn a_new_file_is_published_as_object_segment_and_head() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("notes/a.md", "hello\n", T0);
    let report = a.sync();
    assert_eq!(report.captured, 1);
    assert_eq!(report.published, 1);

    let stream = a.engine.ledger().stream();
    let segments = keys_under(&remote, "logs/");
    assert_eq!(segments.len(), 1, "{segments:?}");
    let prefix = format!("logs/{stream}/0000000000000001-0000000000000001.");
    let suffix = segments[0]
        .strip_prefix(&prefix)
        .and_then(|rest| rest.strip_suffix(".jsonl"))
        .unwrap_or_else(|| panic!("unexpected segment name {}", segments[0]));
    assert_eq!(suffix.len(), 16);
    assert!(
        suffix
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );

    let mut expected = vec![
        "format.json".to_owned(),
        format!("objects/58/{HELLO}"),
        segments[0].clone(),
        layout::head(&stream),
    ];
    expected.sort();
    assert_eq!(remote.keys(), expected);

    let head = head(&remote, &stream);
    assert_eq!(head["last_seq"], 1);
    assert_eq!(head["stream"], stream.to_string());
    assert_eq!(head["segments"][0]["name"], segments[0].as_str());
    assert_eq!(head["segments"][0]["first"], 1);
    assert_eq!(head["segments"][0]["last"], 1);
}

#[test]
fn a_second_replica_materializes_the_file_with_its_mtime() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("notes/a.md", "hello\n", T0 + 123);
    a.sync();

    let mut b = replica(&remote, "hw-b");
    let report = b.sync();
    assert_eq!(report.applied, vec![RelPath::new("notes/a.md").unwrap()]);
    assert_eq!(b.read("notes/a.md").as_deref(), Some("hello\n"));
    assert_eq!(b.mtime_ms("notes/a.md"), T0 + 123);
    assert_eq!(b.tree(), a.tree());
}

#[test]
fn an_unchanged_tree_publishes_nothing() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "one\n", T0);
    a.sync();
    let puts = remote.counts().puts;
    let report = a.sync();
    assert_eq!(report.captured, 0);
    assert_eq!(report.published, 0);
    assert_eq!(remote.counts().puts, puts);
}

#[test]
fn an_edit_observes_the_previous_revision() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "one\n", T0);
    a.sync();
    a.write("a.md", "two\n", T0 + 1_000);
    let report = a.sync();
    assert_eq!(report.captured, 1);

    let segments = keys_under(&remote, "logs/");
    assert_eq!(segments.len(), 2, "{segments:?}");
    let first = segment_revisions(&remote, &segments[0]);
    let second = segment_revisions(&remote, &segments[1]);
    assert_eq!(
        second[0].mutations[0].observed,
        BTreeSet::from([first[0].id])
    );
    assert_eq!(head(&remote, &a.engine.ledger().stream())["last_seq"], 2);
}

#[test]
fn a_deletion_propagates_and_empty_parents_are_removed() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    a.write("projects/x/a.md", "doomed\n", T0);
    a.write("keep.md", "kept\n", T0);
    a.sync();
    b.sync();
    assert_eq!(b.read("projects/x/a.md").as_deref(), Some("doomed\n"));

    a.delete("projects/x/a.md");
    assert_eq!(a.sync().captured, 1);
    b.sync();
    assert_eq!(b.read("projects/x/a.md"), None);
    assert!(!b.root().join("projects").exists());
    assert_eq!(b.tree().keys().collect::<Vec<_>>(), vec!["keep.md"]);
}

#[test]
fn a_touched_but_identical_file_creates_no_revision() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "same\n", T0);
    a.sync();
    a.write("a.md", "same\n", T0 + 5_000);
    let report = a.sync();
    assert_eq!(report.captured, 0);
    assert_eq!(report.published, 0);
}

#[test]
fn publish_resumes_after_a_failure_between_segment_and_head() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "one\n", T0);
    remote.hold("heads/");
    wait_until(|| {
        a.engine.step(&Work::all()).expect("a step");
        !keys_under(&remote, "logs/").is_empty()
    });
    remote.fail_next(1);
    assert!(a.engine.step(&Work::all()).is_err(), "the head poll fails");
    assert_eq!(keys_under(&remote, "heads/").len(), 0);

    a.reopen(Box::new(remote.clone()));
    remote.release("heads/");
    a.sync();
    let stream = a.engine.ledger().stream();
    assert_eq!(keys_under(&remote, "logs/").len(), 1);
    assert_eq!(head(&remote, &stream)["last_seq"], 1);
    assert_eq!(a.engine.ledger().outbox().unwrap().len(), 0);
}

#[test]
fn discover_applies_segments_in_order_and_advances_the_cursor() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    for (n, name) in ["a.md", "b.md", "c.md"].iter().enumerate() {
        a.write(name, &format!("{name}\n"), T0 + i64::try_from(n).unwrap());
        a.sync();
    }
    assert_eq!(keys_under(&remote, "logs/").len(), 3);

    let mut b = replica(&remote, "hw-b");
    let report = b.sync();
    assert_eq!(report.discovered, 3);
    assert_eq!(b.tree(), a.tree());
    let cursor = b
        .engine
        .ledger()
        .cursor(a.engine.ledger().stream())
        .unwrap()
        .expect("a cursor for the first replica's stream");
    assert_eq!(cursor.seq, 3);
}

#[test]
fn a_store_for_another_workspace_is_refused() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "one\n", T0);
    a.sync();
    let keys = remote.keys();

    let mut other = Replica::new(Box::new(remote.clone()), workspace(2), "hw-b");
    other.write("mine.md", "local\n", T0);
    let error = other.try_sync().expect_err("another workspace's store");
    assert!(format!("{error:#}").contains("workspace"), "{error:#}");
    assert_eq!(remote.keys(), keys);
    assert_eq!(other.tree().keys().collect::<Vec<_>>(), vec!["mine.md"]);
    assert_eq!(other.engine.ledger().outbox().unwrap().len(), 0);
}

#[test]
fn a_store_with_an_unknown_required_feature_is_refused() {
    let remote = MemoryRemote::new();
    let format = serde_json::json!({
        "protocol": 2,
        "workspace": workspace(1).to_string(),
        "required": ["checkpoints"],
        "created_by": "11111111-1111-4111-8111-111111111111",
        "created_at": T0,
    });
    upload(&remote, layout::FORMAT, format.to_string().as_bytes());

    let mut b = replica(&remote, "hw-b");
    b.write("mine.md", "local\n", T0);
    let error = b.try_sync().expect_err("an unknown required feature");
    assert!(format!("{error:#}").contains("checkpoints"), "{error:#}");
    assert_eq!(remote.keys(), vec![layout::FORMAT.to_owned()]);
    assert_eq!(b.read("mine.md").as_deref(), Some("local\n"));
    assert_eq!(b.mtime_ms("mine.md"), T0);
}

/// A writable directory on another device than the temporary directory.
fn another_device() -> Option<PathBuf> {
    let here = fs::metadata(std::env::temp_dir()).ok()?.dev();
    let mut candidates: Vec<PathBuf> = vec![PathBuf::from("/dev/shm")];
    if let Ok(volumes) = fs::read_dir("/Volumes") {
        candidates.extend(volumes.filter_map(Result::ok).map(|entry| entry.path()));
    }
    candidates.into_iter().find(|dir| {
        fs::metadata(dir).is_ok_and(|meta| meta.is_dir() && meta.dev() != here)
            && tempfile::tempdir_in(dir).is_ok()
    })
}

#[test]
fn open_refuses_a_staging_directory_on_another_device() {
    let Some(elsewhere) = another_device() else {
        eprintln!("skipping: this machine has one writable volume");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let staging = tempfile::tempdir_in(&elsewhere).unwrap();
    let mut config = config(dir.path(), workspace(1), "hw-a");
    config.staging_dir = staging.path().to_path_buf();
    fs::create_dir_all(&config.root).unwrap();
    let opened = Engine::open(
        config,
        Box::new(MemoryRemote::new()),
        Vec::new(),
        Box::new(brain_sync::testing::ManualClock::new(0)),
    );
    let error = opened.err().expect("a staging directory on another device");
    assert!(format!("{error:#}").contains("device"), "{error:#}");
}

#[test]
fn applied_paths_are_reported_once_per_step() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "a\n", T0);
    a.write("deep/b.md", "b\n", T0);
    a.sync();

    let mut b = replica(&remote, "hw-b");
    let calls: Arc<Mutex<Vec<Vec<RelPath>>>> = Arc::default();
    let seen = Arc::clone(&calls);
    b.engine.on_applied(Box::new(move |paths: &[RelPath]| {
        seen.lock().unwrap().push(paths.to_vec());
    }));
    let report = b.sync();
    let calls = calls.lock().unwrap().clone();
    assert_ne!(calls.len(), 0);
    assert!(calls.iter().all(|paths| !paths.is_empty()));
    let flat: Vec<RelPath> = calls.into_iter().flatten().collect();
    assert_eq!(flat, report.applied);
    let unique: BTreeSet<&str> = flat.iter().map(RelPath::as_str).collect();
    assert_eq!(unique, BTreeSet::from(["a.md", "deep/b.md"]));
    assert_eq!(flat.len(), 2);
    assert!(Path::new(&b.root().join("deep/b.md")).exists());
}

#[test]
fn a_settled_step_is_reported_after_the_paths_it_applied() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "a\n", T0);
    a.sync();

    let mut b = replica(&remote, "hw-b");
    let events: Arc<Mutex<Vec<String>>> = Arc::default();
    let applied = Arc::clone(&events);
    b.engine.on_applied(Box::new(move |paths: &[RelPath]| {
        let mut events = applied.lock().unwrap();
        events.extend(paths.iter().map(|path| path.as_str().to_owned()));
    }));
    let settled = Arc::clone(&events);
    b.engine.on_settled(Box::new(move || {
        settled.lock().unwrap().push("settled".to_owned());
    }));
    let report = b.sync();
    assert!(report.settled);
    let events = events.lock().unwrap().clone();
    let first_applied = events.iter().position(|event| event == "a.md");
    let last_settled = events.iter().rposition(|event| event == "settled");
    assert!(first_applied.is_some(), "{events:?}");
    assert_eq!(last_settled, Some(events.len() - 1), "{events:?}");
    assert!(first_applied < last_settled, "{events:?}");
}

#[test]
fn a_waiting_upload_does_not_place_again_on_every_step() {
    let remote = MemoryRemote::new();
    let mut a = slots::replica(&remote, "hw-a");
    a.sync();
    let placements = Arc::new(AtomicUsize::new(0));
    a.engine.set_test_hooks(Hooks {
        placements: Some(Arc::clone(&placements)),
        ..Hooks::default()
    });
    let big = slots::large("big");
    remote.hold(&slots::object_key(&big));
    a.write("big.bin", &big, T0);
    a.write("small.md", "small\n", T0);
    let s = slots::stream(&a);
    wait_until(|| {
        slots::step(&mut a);
        slots::last_seq(&remote, s) == 1
    });
    // Only the large upload runs: nothing placement reads changes.
    let before = placements.load(Ordering::SeqCst);
    for _ in 0..20 {
        a.engine
            .step(&Work {
                capture: Capture::None,
                ..Work::all()
            })
            .expect("a step");
    }
    assert_eq!(placements.load(Ordering::SeqCst), before);
    remote.release(&slots::object_key(&big));
    a.sync();
    assert_eq!(
        slots::published(&remote, s),
        vec![
            (1, slots::paths(&["small.md"])),
            (2, slots::paths(&["big.bin"]))
        ]
    );
}
