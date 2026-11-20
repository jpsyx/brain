//! A long remote history for the scale harness (plan unit M2.8): one
//! stream whose revisions edit a few files over and over, each edit
//! observing the one before it, as a busy workspace's log would.

use std::collections::{BTreeMap, BTreeSet};

use brain_sync::model::{encode_line, seal};
use brain_sync::testing::MemoryRemote;
use brain_sync::{
    Digest, Mutation, Placed, RelPath, ReplicaId, RevisionId, StreamId, Target, Value, layout,
};
use serde_json::json;
use sha2::{Digest as _, Sha256};

use super::replica::upload;

/// The most mutations a segment holds (contract 5.5).
const SEGMENT: usize = 5_000;

fn sha256(bytes: &[u8]) -> Digest {
    Digest(Sha256::digest(bytes).into())
}

/// Publishes `revisions` one-file revisions, round-robin over `paths`
/// files, as one stream's segments and head. Only each file's final
/// version is uploaded as a blob: superseded ones are never fetched.
/// Returns the paths.
pub fn publish(remote: &MemoryRemote, revisions: usize, paths: usize, at: i64) -> Vec<String> {
    let stream = StreamId(uuid::Uuid::from_u128(
        0x7777_7777_7777_4777_8777_0000_0000_0001,
    ));
    let replica = ReplicaId(uuid::Uuid::from_u128(
        0x8888_8888_8888_4888_8888_0000_0000_0001,
    ));
    let names: Vec<String> = (0..paths).map(|n| format!("history/h{n:03}.md")).collect();
    let mut last: Vec<Option<RevisionId>> = vec![None; paths];
    let mut current: Vec<String> = vec![String::new(); paths];
    let mut lines = Vec::with_capacity(revisions);
    for index in 0..revisions {
        let slot = index % paths;
        let content = format!("{} version {index}\n", names[slot]);
        let when = at + i64::try_from(index).expect("a small index");
        let mutation = Mutation {
            target: Target::File(RelPath::new(&names[slot]).expect("a valid path")),
            value: Value::Blob {
                sha256: sha256(content.as_bytes()),
                len: content.len() as u64,
            },
            observed: last[slot].iter().copied().collect::<BTreeSet<_>>(),
            at: when,
            mtime_ms: Some(when),
            ext: BTreeMap::new(),
        };
        let revision = seal(replica, "member", when, vec![mutation]).expect("a revision");
        let placed = Placed {
            stream,
            seq: index as u64 + 1,
        };
        lines.push(encode_line(&revision, &placed).expect("a line"));
        last[slot] = Some(revision.id);
        current[slot] = content;
    }
    for content in &current {
        let key = layout::object(&sha256(content.as_bytes()));
        upload(remote, &key, content.as_bytes());
    }
    let mut segments = Vec::new();
    for (chunk, batch) in lines.chunks(SEGMENT).enumerate() {
        let first = (chunk * SEGMENT) as u64 + 1;
        let last_seq = first + batch.len() as u64 - 1;
        let mut bytes = batch.join("\n");
        bytes.push('\n');
        let key = layout::segment(&stream, first, last_seq, &sha256(bytes.as_bytes()));
        upload(remote, &key, bytes.as_bytes());
        segments.push(json!({"first": first, "last": last_seq, "name": key}));
    }
    let head = json!({
        "stream": stream.to_string(),
        "replica": replica.to_string(),
        "last_seq": revisions,
        "segments": segments,
    });
    upload(remote, &layout::head(&stream), head.to_string().as_bytes());
    names
}
