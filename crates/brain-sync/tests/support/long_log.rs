//! A stream whose every revision is a segment of its own, as a Mac that
//! publishes each edit alone leaves its log (M7.5): thousands of segment
//! names, far more than the 64 its head lists.

use std::collections::{BTreeMap, BTreeSet};

use brain_sync::model::{encode_line, seal};
use brain_sync::testing::MemoryRemote;
use brain_sync::{
    Digest, Mutation, Placed, RelPath, ReplicaId, RevisionId, StreamId, Target, Value, layout,
};
use serde_json::{Value as Json, json};
use sha2::{Digest as _, Sha256};

use super::replica::upload;

/// The path every revision of the log edits.
pub const PATH: &str = "log/current.md";

/// How many segments a head lists (contract 5.5).
const HEAD_SEGMENTS: usize = 64;

fn sha256(bytes: &[u8]) -> Digest {
    Digest(Sha256::digest(bytes).into())
}

/// The content the revision at `seq` writes to [`PATH`].
#[must_use]
pub fn content(seq: u64) -> String {
    format!("version {seq}\n")
}

pub struct LongLog {
    pub stream: StreamId,
    replica: ReplicaId,
    remote: MemoryRemote,
    segments: Vec<Json>,
    last: Option<RevisionId>,
}

impl LongLog {
    #[must_use]
    pub fn new(remote: &MemoryRemote) -> Self {
        Self {
            stream: StreamId(uuid::Uuid::from_u128(
                0x9999_9999_9999_4999_8999_0000_0000_0001,
            )),
            replica: ReplicaId(uuid::Uuid::from_u128(
                0xaaaa_aaaa_aaaa_4aaa_8aaa_0000_0000_0001,
            )),
            remote: remote.clone(),
            segments: Vec::new(),
            last: None,
        }
    }

    /// The sequence of the newest revision.
    #[must_use]
    pub fn last_seq(&self) -> u64 {
        self.segments.len() as u64
    }

    /// Publishes `n` more revisions of [`PATH`], each observing the one
    /// before it, each in its own segment, then the newest content's blob and
    /// the head.
    pub fn publish(&mut self, n: usize, at: i64) {
        for _ in 0..n {
            let seq = self.last_seq() + 1;
            let content = content(seq);
            let when = at + i64::try_from(seq).expect("a small sequence");
            let mutation = Mutation {
                target: Target::File(RelPath::new(PATH).expect("a valid path")),
                value: Value::Blob {
                    sha256: sha256(content.as_bytes()),
                    len: content.len() as u64,
                },
                observed: self.last.iter().copied().collect::<BTreeSet<_>>(),
                at: when,
                mtime_ms: Some(when),
                ext: BTreeMap::new(),
            };
            let revision = seal(self.replica, "member", when, vec![mutation]).expect("a revision");
            let placed = Placed {
                stream: self.stream,
                seq,
            };
            let mut bytes = encode_line(&revision, &placed).expect("a line");
            bytes.push('\n');
            let key = layout::segment(&self.stream, seq, seq, &sha256(bytes.as_bytes()));
            upload(&self.remote, &key, bytes.as_bytes());
            self.segments
                .push(json!({"first": seq, "last": seq, "name": key}));
            self.last = Some(revision.id);
        }
        let newest = content(self.last_seq());
        let blob = layout::object(&sha256(newest.as_bytes()));
        upload(&self.remote, &blob, newest.as_bytes());
        let listed = &self.segments[self.segments.len().saturating_sub(HEAD_SEGMENTS)..];
        let head = json!({
            "stream": self.stream.to_string(),
            "replica": self.replica.to_string(),
            "last_seq": self.last_seq(),
            "segments": listed,
        });
        upload(
            &self.remote,
            &layout::head(&self.stream),
            head.to_string().as_bytes(),
        );
    }
}
