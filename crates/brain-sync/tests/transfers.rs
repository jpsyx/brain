//! Transfer slots, large files and publish-time sequences (plan unit M2.5,
//! design D11 and 4.5), on the in-memory remote with holds. The large
//! threshold is 1 KiB here. Tests wait for conditions, never for time.

mod support;

use brain_sync::model::decode_line;
use brain_sync::testing::{MemoryRemote, Rng};
use brain_sync::{Digest, StepReport, StreamId, Target, TransferProgress, Work, layout};
use serde_json::Value as Json;
use sha2::{Digest as _, Sha256};
use support::recording::Recording;
use support::replica::{Replica, T0, fetch, wait_until, workspace};

const THRESHOLD: u64 = 1024;

fn replica(remote: &MemoryRemote, hardware: &str) -> Replica {
    Replica::with_config(Box::new(remote.clone()), workspace(1), hardware, |config| {
        config.large_threshold = THRESHOLD;
    })
}

/// Content over the threshold, distinct per tag.
fn large(tag: &str) -> String {
    let line = format!("{tag}: a line of a large file\n");
    line.repeat(2 * 1024 / line.len() + 1)
}

fn object_key(content: &str) -> String {
    layout::object(&Digest(Sha256::digest(content.as_bytes()).into()))
}

fn step(replica: &mut Replica) -> StepReport {
    replica.engine.step(&Work::all()).expect("a step")
}

fn outbox(replica: &Replica) -> Vec<Option<u64>> {
    let rows = replica.engine.ledger().outbox().expect("the outbox");
    rows.iter().map(|row| row.seq).collect()
}

fn stream(replica: &Replica) -> StreamId {
    replica.engine.ledger().stream()
}

/// The head's `last_seq`, or 0 while the stream has no head.
fn last_seq(remote: &MemoryRemote, stream: StreamId) -> u64 {
    let key = layout::head(&stream);
    if !remote.keys().contains(&key) {
        return 0;
    }
    let head: Json = serde_json::from_slice(&fetch(remote, &key)).expect("a head document");
    head["last_seq"].as_u64().expect("a last sequence")
}

/// Every revision of `stream` in its segments: its sequence and the paths
/// it changes, in sequence order.
fn published(remote: &MemoryRemote, stream: StreamId) -> Vec<(u64, Vec<String>)> {
    let prefix = format!("logs/{stream}/");
    let mut out = Vec::new();
    for key in remote.keys().iter().filter(|key| key.starts_with(&prefix)) {
        let text = String::from_utf8(fetch(remote, key)).expect("a UTF-8 segment");
        for line in text.lines() {
            let (revision, placed) = decode_line(line).expect("a valid line");
            let paths = revision
                .mutations
                .iter()
                .map(|mutation| match &mutation.target {
                    Target::File(path) => path.as_str().to_owned(),
                    other => panic!("not a file target: {other:?}"),
                })
                .collect();
            out.push((placed.seq, paths));
        }
    }
    out.sort();
    out
}

fn paths(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// Steps `replica` until its outbox holds `n` revisions.
fn captured(replica: &mut Replica, n: usize) {
    wait_until(|| {
        step(replica);
        outbox(replica).len() == n
    });
}

#[test]
fn a_small_edit_publishes_while_a_large_upload_is_held() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let big = large("big");
    remote.hold(&object_key(&big));
    a.write("big.bin", &big, T0);
    captured(&mut a, 1);
    a.write("small.md", "small\n", T0 + 1);
    let s = stream(&a);
    wait_until(|| {
        step(&mut a);
        last_seq(&remote, s) == 1
    });
    assert_eq!(published(&remote, s), vec![(1, paths(&["small.md"]))]);
    assert!(
        !remote.keys().contains(&object_key(&big)),
        "still uploading"
    );

    remote.release(&object_key(&big));
    a.sync();
    assert_eq!(
        published(&remote, s),
        vec![(1, paths(&["small.md"])), (2, paths(&["big.bin"]))]
    );
    let mut b = replica(&remote, "hw-b");
    b.sync();
    assert_eq!(b.tree(), a.tree());
}

#[test]
fn a_small_download_installs_while_a_large_download_is_held() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let big = large("big");
    a.write("big.bin", &big, T0);
    a.write("small.md", "small\n", T0);
    a.sync();

    remote.hold(&object_key(&big));
    let mut b = replica(&remote, "hw-b");
    let mut report = StepReport::default();
    wait_until(|| {
        report = step(&mut b);
        b.read("small.md").is_some()
    });
    assert_eq!(b.read("big.bin"), None);
    assert!(
        report
            .transfers
            .iter()
            .any(|transfer| !transfer.upload && transfer.label == "big.bin"),
        "{:?}",
        report.transfers
    );
    remote.release(&object_key(&big));
    b.sync();
    assert_eq!(b.tree(), a.tree());
}

#[test]
fn a_large_file_is_its_own_revision() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("one.md", "one\n", T0);
    a.write("two.md", "two\n", T0);
    a.write("big.bin", &large("big"), T0);
    let report = a.sync();
    assert_eq!(report.captured, 2);
    let mut changed: Vec<Vec<String>> = published(&remote, stream(&a))
        .into_iter()
        .map(|(_, paths)| paths)
        .collect();
    changed.sort();
    assert_eq!(
        changed,
        vec![paths(&["big.bin"]), paths(&["one.md", "two.md"])]
    );
}

#[test]
fn a_later_save_of_the_same_file_waits_for_the_earlier_one() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let first = large("first");
    remote.hold(&object_key(&first));
    a.write("big.bin", &first, T0);
    captured(&mut a, 1);
    // The second save is small, so its upload is not queued behind the
    // first: only the placement rule can hold it back.
    a.write("big.bin", "second\n", T0 + 1);
    wait_until(|| {
        step(&mut a);
        outbox(&a).len() == 2 && remote.keys().contains(&object_key("second\n"))
    });
    for _ in 0..5 {
        step(&mut a);
    }
    assert_eq!(outbox(&a), vec![None, None], "nothing placed");
    assert_eq!(last_seq(&remote, stream(&a)), 0);

    remote.release(&object_key(&first));
    a.sync();
    assert_eq!(
        published(&remote, stream(&a)),
        vec![(1, paths(&["big.bin"])), (2, paths(&["big.bin"]))]
    );
    let mut b = replica(&remote, "hw-b");
    b.sync();
    assert_eq!(b.read("big.bin").as_deref(), Some("second\n"));
}

#[test]
fn an_unrelated_later_revision_does_not_wait() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let first = large("first");
    remote.hold(&object_key(&first));
    a.write("big.bin", &first, T0);
    captured(&mut a, 1);
    a.write("big.bin", "second\n", T0 + 1);
    captured(&mut a, 2);
    a.write("other.md", "other\n", T0 + 2);
    let s = stream(&a);
    wait_until(|| {
        step(&mut a);
        last_seq(&remote, s) == 1
    });
    assert_eq!(published(&remote, s), vec![(1, paths(&["other.md"]))]);

    remote.release(&object_key(&first));
    a.sync();
    assert_eq!(
        published(&remote, s),
        vec![
            (1, paths(&["other.md"])),
            (2, paths(&["big.bin"])),
            (3, paths(&["big.bin"]))
        ]
    );
}

#[test]
fn control_objects_never_wait_behind_blobs() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "same\n", T0);
    a.sync();
    remote.hold("objects/");
    a.write("big.bin", &large("big"), T0 + 1);
    captured(&mut a, 1);
    // Its blob is already remote.
    a.write("copy.md", "same\n", T0 + 2);
    let s = stream(&a);
    wait_until(|| {
        step(&mut a);
        last_seq(&remote, s) == 2
    });
    assert_eq!(
        published(&remote, s),
        vec![(1, paths(&["a.md"])), (2, paths(&["copy.md"]))]
    );
    remote.release("objects/");
    a.sync();
    assert_eq!(last_seq(&remote, s), 3);
}

#[test]
fn a_publish_does_not_wait_for_a_discover_cycle_to_finish() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    b.write("b0.md", "b0\n", T0);
    b.sync();
    for name in ["a1.md", "a2.md", "a3.md"] {
        a.write(name, "a\n", T0);
        a.sync();
    }
    let (recording, gets) = Recording::new(Box::new(remote));
    b.reopen(Box::new(recording));
    wait_until(|| {
        step(&mut b);
        gets.under("heads/") == 1
    });
    // Capture runs while discover fetches A's stream, so the publisher must
    // read its own head through the same control slot.
    b.write("b1.md", "b1\n", T0 + 1);
    b.sync();
    let keys = gets.keys();
    let own = layout::head(&stream(&b));
    let own_at = keys
        .iter()
        .position(|key| *key == own)
        .expect("own head read");
    let last_segment = keys
        .iter()
        .rposition(|key| key.starts_with(&format!("logs/{}/", stream(&a))))
        .expect("A's segments read");
    assert!(own_at < last_segment, "{keys:#?}");
    a.sync();
    assert_eq!(b.tree(), a.tree());
}

#[test]
fn a_changed_generation_restarts_transfers() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.sync();
    let puts = remote.counts().puts;
    let big = large("big");
    remote.hold(&object_key(&big));
    a.write("big.bin", &big, T0);
    wait_until(|| {
        step(&mut a);
        remote.counts().puts == puts + 1
    });
    remote.bump_generation();
    wait_until(|| {
        step(&mut a);
        remote.counts().puts == puts + 2
    });
    remote.release(&object_key(&big));
    a.sync();
    assert_eq!(
        published(&remote, stream(&a)),
        vec![(1, paths(&["big.bin"]))]
    );
}

#[test]
fn a_failed_upload_is_retried_while_other_work_continues() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.sync();
    let big = large("big");
    remote.fail_jobs(&object_key(&big), 1);
    a.write("big.bin", &big, T0);
    a.write("small.md", "small\n", T0);
    let s = stream(&a);
    wait_until(|| {
        step(&mut a);
        last_seq(&remote, s) == 1
    });
    assert_eq!(published(&remote, s), vec![(1, paths(&["small.md"]))]);

    // The retry waits one second on the engine's clock.
    let puts = remote.counts().puts;
    for _ in 0..5 {
        step(&mut a);
    }
    assert_eq!(remote.counts().puts, puts, "not retried yet");
    a.clock.advance(1_000);
    a.sync();
    assert_eq!(
        published(&remote, s),
        vec![(1, paths(&["small.md"])), (2, paths(&["big.bin"]))]
    );
}

#[test]
fn transfer_progress_is_reported() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let big = large("big");
    remote.hold(&object_key(&big));
    a.write("big.bin", &big, T0);
    let mut report = StepReport::default();
    wait_until(|| {
        report = step(&mut a);
        report
            .transfers
            .iter()
            .any(|transfer| transfer.label == "big.bin")
    });
    assert_eq!(
        report.transfers,
        vec![TransferProgress {
            upload: true,
            label: "big.bin".to_owned(),
            bytes: 0,
            total: Some(big.len() as u64),
        }]
    );
}

#[test]
fn out_of_order_publishing_converges() {
    let remote = MemoryRemote::new();
    let mut replicas: Vec<Replica> = ["hw-a", "hw-b", "hw-c"]
        .into_iter()
        .map(|hardware| replica(&remote, hardware))
        .collect();
    let names = ["n1.md", "n2.md", "big1.bin", "big2.bin"];
    let mut rng = Rng::new(25);
    let mut held = Vec::new();
    for round in 0..8_i64 {
        for (index, replica) in (0_i64..).zip(replicas.iter_mut()) {
            if rng.chance(2, 3) {
                let name = names[usize::try_from(rng.below(4)).unwrap()];
                let tag = format!("{round}-{index}");
                let content = if rng.chance(1, 2) {
                    large(&tag)
                } else {
                    format!("{tag}\n")
                };
                if content.len() as u64 > THRESHOLD && rng.chance(1, 2) {
                    remote.hold(&object_key(&content));
                    held.push(object_key(&content));
                }
                replica.write(name, &content, T0 + round * 10 + index);
            }
            for _ in 0..rng.below(4) {
                step(replica);
            }
        }
    }
    for key in &held {
        remote.release(key);
    }
    for _ in 0..3 {
        for replica in &mut replicas {
            replica.sync();
        }
    }
    assert_eq!(replicas[0].tree(), replicas[1].tree());
    assert_eq!(replicas[0].tree(), replicas[2].tree());
    for replica in &replicas {
        let seqs: Vec<u64> = published(&remote, stream(replica))
            .into_iter()
            .map(|(seq, _)| seq)
            .collect();
        let expected: Vec<u64> = (1..=seqs.len() as u64).collect();
        assert_eq!(seqs, expected, "contiguous from 1, never repeated");
    }
}
