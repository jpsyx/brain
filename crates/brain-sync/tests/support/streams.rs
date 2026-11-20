//! What the remote's logs hold, read whole (plan unit M2.7): every stream's
//! sequences must run from 1 with no gap and no repeat, and no revision may
//! be published twice.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use brain_sync::model::decode_line;
use brain_sync::testing::MemoryRemote;
use brain_sync::{RevisionId, StreamId};

use super::replica::fetch;

/// Every segment in the in-memory remote, by key.
#[must_use]
pub fn memory_segments(remote: &MemoryRemote) -> BTreeMap<String, Vec<u8>> {
    remote
        .keys()
        .into_iter()
        .filter(|key| key.starts_with("logs/"))
        .map(|key| {
            let bytes = fetch(remote, &key);
            (key, bytes)
        })
        .collect()
}

/// Every segment in a local-directory remote, by key. Files that are not
/// segments, such as a partial upload a killed daemon left, are skipped.
#[must_use]
pub fn directory_segments(remote: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let Ok(streams) = fs::read_dir(remote.join("logs")) else {
        return out;
    };
    for stream in streams {
        let stream = stream.expect("a stream directory").path();
        for segment in fs::read_dir(&stream).expect("list a stream") {
            let path = segment.expect("a segment").path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            let stream_name = stream.file_name().and_then(|n| n.to_str()).unwrap_or("");
            out.insert(
                format!("logs/{stream_name}/{name}"),
                fs::read(&path).expect("read a segment"),
            );
        }
    }
    out
}

/// Asserts every stream's sequences run from 1 without a gap or a repeat
/// and no revision is in two places. Returns how many revisions each
/// stream holds.
pub fn assert_contiguous(segments: &BTreeMap<String, Vec<u8>>) -> BTreeMap<StreamId, usize> {
    let mut seqs: BTreeMap<StreamId, Vec<u64>> = BTreeMap::new();
    let mut seen: BTreeSet<RevisionId> = BTreeSet::new();
    for (key, bytes) in segments {
        let text = std::str::from_utf8(bytes).expect("a UTF-8 segment");
        for line in text.lines() {
            let (revision, placed) =
                decode_line(line).unwrap_or_else(|error| panic!("{key}: {error}"));
            assert!(
                seen.insert(revision.id),
                "revision {} is published twice",
                revision.id
            );
            seqs.entry(placed.stream).or_default().push(placed.seq);
        }
    }
    seqs.into_iter()
        .map(|(stream, mut list)| {
            list.sort_unstable();
            let expected: Vec<u64> = (1..=list.len() as u64).collect();
            assert_eq!(list, expected, "stream {stream} is not contiguous from 1");
            (stream, list.len())
        })
        .collect()
}
