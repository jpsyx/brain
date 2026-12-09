//! Bounded revisions and segments, published and discovered one segment at a
//! time (plan unit M2.3, clarification C18). Tests wait for conditions, never
//! for time.

mod support;

use brain_sync::model::decode_line;
use brain_sync::testing::MemoryRemote;
use brain_sync::{Capture, Remote, StreamId, Work, layout};
use serde_json::Value as Json;
use support::recording::Recording;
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

/// The mutation count of each revision of one segment, in line order.
fn revision_sizes(remote: &MemoryRemote, key: &str) -> Vec<usize> {
    String::from_utf8(fetch(remote, key))
        .expect("a UTF-8 segment")
        .lines()
        .map(|line| decode_line(line).expect("a valid line").0.mutations.len())
        .collect()
}

/// Steps without a reconcile scan, so a large tree is walked once.
const fn hinted() -> Work {
    Work {
        capture: Capture::Hints,
        discover: false,
        ..Work::all()
    }
}

#[test]
fn a_large_backlog_is_split_into_bounded_revisions_and_segments() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    for n in 0..12_001 {
        a.write(&format!("d{:03}/f{n}.md", n / 100), &format!("{n}\n"), T0);
    }
    // 12 revisions of 1,000 and one of 1. Blobs go up in batches of 500, so
    // the first revision is placed alone as soon as its blobs are remote.
    // Holding its head until every blob is up makes the second placement
    // take the other 12: segments 2-6, 7-11 and 12-13.
    let stream = a.engine.ledger().stream();
    remote.hold("heads/");
    a.engine.step(&Work::all()).expect("a first step");
    wait_until(|| {
        a.engine.step(&hinted()).expect("a step");
        keys_under(&remote, "objects/").len() == 12_001
    });
    assert_eq!(keys_under(&remote, "logs/").len(), 1);
    let third = format!("logs/{stream}/0000000000000012-");
    remote.hold(&third);
    remote.release("heads/");
    wait_until(|| {
        a.engine.step(&hinted()).expect("a step");
        keys_under(&remote, "logs/").len() == 3
    });
    assert_eq!(
        head(&remote, &stream)["last_seq"],
        1,
        "the head waits for the placement's last segment"
    );
    a.reopen(Box::new(remote.clone()));
    remote.release(&third);
    a.sync();
    assert_eq!(
        a.engine.ledger().stream(),
        stream,
        "resumed, not restreamed"
    );

    let segments = keys_under(&remote, "logs/");
    let sizes: Vec<Vec<usize>> = segments
        .iter()
        .map(|key| revision_sizes(&remote, key))
        .collect();
    let revisions: Vec<usize> = sizes.iter().flatten().copied().collect();
    assert_eq!(revisions.len(), 13, "{sizes:?}");
    assert!(revisions.iter().all(|&n| n <= 1_000), "{sizes:?}");
    assert_eq!(revisions.iter().sum::<usize>(), 12_001);
    assert!(
        sizes.iter().all(|seg| seg.iter().sum::<usize>() <= 5_000),
        "{sizes:?}"
    );

    let head = head(&remote, &a.engine.ledger().stream());
    assert_eq!(head["last_seq"], 13);
    let listed: Vec<&str> = head["segments"]
        .as_array()
        .expect("a segment list")
        .iter()
        .map(|segment| segment["name"].as_str().expect("a name"))
        .collect();
    assert_eq!(
        listed,
        segments.iter().map(String::as_str).collect::<Vec<_>>()
    );
    assert_eq!(a.engine.ledger().outbox().unwrap().len(), 0);
}

#[test]
fn discover_commits_each_segment_separately() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    for name in ["a.md", "b.md", "c.md"] {
        a.write(name, &format!("{name}\n"), T0);
        a.sync();
    }
    let segments = keys_under(&remote, "logs/");
    assert_eq!(segments.len(), 3);
    let second = fetch(&remote, &segments[1]);
    remote
        .delete(&segments[1])
        .expect("remove the second segment");

    let mut b = replica(&remote, "hw-b");
    let install = Work {
        capture: Capture::None,
        publish: false,
        discover: false,
        ..Work::all()
    };
    let mut work = Work::all();
    wait_until(|| {
        let failed = b.engine.step(&work).is_err();
        work = install;
        failed
    });
    b.engine
        .run_until_settled(&install, LIVENESS)
        .expect("install what was discovered");
    assert_eq!(b.read("a.md").as_deref(), Some("a.md\n"));
    assert_eq!(b.read("b.md"), None);
    assert_eq!(b.read("c.md"), None);
    let stream = a.engine.ledger().stream();
    let cursor = |b: &Replica| b.engine.ledger().cursor(stream).unwrap().unwrap().seq;
    assert_eq!(cursor(&b), 1);

    upload(&remote, &segments[1], &second);
    b.sync();
    assert_eq!(b.tree(), a.tree());
    assert_eq!(cursor(&b), 3);
}

#[test]
fn a_reader_far_behind_lists_the_log() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    for n in 0..70 {
        a.write(&format!("n{n:02}.md"), &format!("{n}\n"), T0);
        a.sync();
    }
    let stream = a.engine.ledger().stream();
    let listed = head(&remote, &stream)["segments"].clone();
    let listed = listed.as_array().expect("a segment list");
    assert_eq!(listed.len(), 64);
    assert_eq!(listed[0]["first"], 7);

    let (recording, gets) = Recording::new(Box::new(remote));
    let mut b = Replica::new(Box::new(recording), workspace(1), "hw-b");
    b.sync();
    assert_eq!(b.tree(), a.tree());
    assert_eq!(gets.under("logs/"), 70, "every segment fetched once");
    assert_eq!(b.engine.ledger().cursor(stream).unwrap().unwrap().seq, 70);
}
