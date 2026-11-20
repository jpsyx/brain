//! Helpers for the transfer tests (plan unit M2.5): replicas with a 1 KiB
//! large threshold, content over it, and readers of what a stream
//! published.

use brain_sync::model::decode_line;
use brain_sync::testing::MemoryRemote;
use brain_sync::{Digest, StepReport, StreamId, Target, Work, layout};
use serde_json::Value as Json;
use sha2::{Digest as _, Sha256};

use super::replica::{Replica, fetch, wait_until, workspace};

pub const THRESHOLD: u64 = 1024;

pub fn replica(remote: &MemoryRemote, hardware: &str) -> Replica {
    Replica::with_config(Box::new(remote.clone()), workspace(1), hardware, |config| {
        config.large_threshold = THRESHOLD;
    })
}

/// Content over the threshold, distinct per tag.
pub fn large(tag: &str) -> String {
    let line = format!("{tag}: a line of a large file\n");
    line.repeat(2 * 1024 / line.len() + 1)
}

pub fn object_key(content: &str) -> String {
    layout::object(&Digest(Sha256::digest(content.as_bytes()).into()))
}

pub fn step(replica: &mut Replica) -> StepReport {
    replica.engine.step(&Work::all()).expect("a step")
}

pub fn outbox(replica: &Replica) -> Vec<Option<u64>> {
    let rows = replica.engine.ledger().outbox().expect("the outbox");
    rows.iter().map(|row| row.seq).collect()
}

pub fn stream(replica: &Replica) -> StreamId {
    replica.engine.ledger().stream()
}

/// The head's `last_seq`, or 0 while the stream has no head.
pub fn last_seq(remote: &MemoryRemote, stream: StreamId) -> u64 {
    let key = layout::head(&stream);
    if !remote.keys().contains(&key) {
        return 0;
    }
    let head: Json = serde_json::from_slice(&fetch(remote, &key)).expect("a head document");
    head["last_seq"].as_u64().expect("a last sequence")
}

/// Every revision of `stream` in its segments: its sequence and the paths
/// it changes, in sequence order.
pub fn published(remote: &MemoryRemote, stream: StreamId) -> Vec<(u64, Vec<String>)> {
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

pub fn paths(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// Steps `replica` until its outbox holds `n` revisions.
pub fn captured(replica: &mut Replica, n: usize) {
    wait_until(|| {
        step(replica);
        outbox(replica).len() == n
    });
}
