use std::collections::{BTreeMap, BTreeSet};

use super::ids::{ReplicaId, RevisionId, StreamId};
use super::target::Target;
use super::value::Value;

/// Sets one target to a value, naming the revisions whose value was on disk
/// when the edit was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mutation {
    pub target: Target,
    pub value: Value,
    pub observed: BTreeSet<RevisionId>,
    /// Edit time, ms since the epoch. Decides ties between unrelated edits.
    pub at: i64,
    /// The file's modification time. Only on file mutations with a blob value.
    pub mtime_ms: Option<i64>,
    /// Unknown wire keys, preserved and included in the id.
    pub ext: BTreeMap<String, serde_json::Value>,
}

/// An immutable batch of mutations from one replica.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    pub id: RevisionId,
    pub replica: ReplicaId,
    pub actor: String,
    /// Capture time, ms since the epoch. Informational.
    pub at: i64,
    pub mutations: Vec<Mutation>,
    /// Unknown wire keys, preserved and included in the id.
    pub ext: BTreeMap<String, serde_json::Value>,
}

/// Where a published revision sits. Not part of its id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Placed {
    pub stream: StreamId,
    pub seq: u64,
}
