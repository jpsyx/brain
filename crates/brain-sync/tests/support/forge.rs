//! Hand-written remote streams (plan unit M2.6): revisions of a kind this
//! engine does not know, and segment lines it cannot read, which no engine
//! would publish.

use std::collections::{BTreeMap, BTreeSet};

use brain_sync::model::{canonical_bytes, encode_line, seal};
use brain_sync::testing::MemoryRemote;
use brain_sync::{Digest, Mutation, Placed, RelPath, ReplicaId, StreamId, Target, Value, layout};
use serde_json::{Value as Json, json};
use sha2::{Digest as _, Sha256};

use super::replica::upload;

/// One remote stream whose lines a test writes by hand, published as one
/// segment and a head.
#[derive(Clone)]
pub struct Forge {
    pub stream: StreamId,
    replica: ReplicaId,
    remote: MemoryRemote,
    lines: Vec<String>,
}

fn sha256(bytes: &[u8]) -> Digest {
    Digest(Sha256::digest(bytes).into())
}

impl Forge {
    /// A stream and replica numbered `n`, on `remote`.
    #[must_use]
    pub fn new(remote: &MemoryRemote, n: u128) -> Self {
        Self {
            stream: StreamId(uuid::Uuid::from_u128(
                0x5555_5555_5555_4555_8555_0000_0000_0000 | n,
            )),
            replica: ReplicaId(uuid::Uuid::from_u128(
                0x6666_6666_6666_4666_8666_0000_0000_0000 | n,
            )),
            remote: remote.clone(),
            lines: Vec::new(),
        }
    }

    fn placed(&self) -> Placed {
        Placed {
            stream: self.stream,
            seq: self.lines.len() as u64 + 1,
        }
    }

    /// Uploads `content` as a blob and adds a revision writing it to `path`.
    pub fn file(&mut self, path: &str, content: &str, at: i64) {
        let digest = sha256(content.as_bytes());
        upload(&self.remote, &layout::object(&digest), content.as_bytes());
        let mutation = Mutation {
            target: Target::File(RelPath::new(path).expect("a valid path")),
            value: Value::Blob {
                sha256: digest,
                len: content.len() as u64,
            },
            observed: BTreeSet::new(),
            at,
            mtime_ms: Some(at),
            ext: BTreeMap::new(),
        };
        let revision = seal(self.replica, "member", at, vec![mutation]).expect("a revision");
        let line = encode_line(&revision, &self.placed()).expect("a line");
        self.lines.push(line);
    }

    /// Adds an authentic revision whose target kind this engine does not
    /// know.
    pub fn unknown_target(&mut self, at: i64) {
        let mut content = json!({
            "actor": "member",
            "at": at,
            "mutations": [{"at": at, "observed": [], "target": {"folder": "x"}, "value": "present"}],
            "replica": self.replica.to_string(),
        });
        let id = sha256(&canonical_bytes(&content).expect("canonical content"));
        let placed = self.placed();
        let map = content.as_object_mut().expect("an object");
        map.insert("id".to_owned(), Json::String(id.to_string()));
        map.insert("stream".to_owned(), Json::String(placed.stream.to_string()));
        map.insert("seq".to_owned(), json!(placed.seq));
        let line =
            String::from_utf8(canonical_bytes(&content).expect("a canonical line")).expect("UTF-8");
        self.lines.push(line);
    }

    /// Spoils the line at `seq`: its content no longer matches its id.
    pub fn tamper(&mut self, seq: u64) {
        let index = usize::try_from(seq - 1).expect("a sequence");
        self.lines[index] =
            self.lines[index].replace("\"actor\":\"member\"", "\"actor\":\"other\"");
    }

    /// Uploads one segment holding every line, and a head listing it.
    pub fn publish(&self) {
        let mut bytes = self.lines.join("\n");
        bytes.push('\n');
        let last = self.lines.len() as u64;
        let key = layout::segment(&self.stream, 1, last, &sha256(bytes.as_bytes()));
        upload(&self.remote, &key, bytes.as_bytes());
        let head = json!({
            "stream": self.stream.to_string(),
            "replica": self.replica.to_string(),
            "last_seq": last,
            "segments": [{"first": 1, "last": last, "name": key}],
        });
        upload(
            &self.remote,
            &layout::head(&self.stream),
            head.to_string().as_bytes(),
        );
    }
}
