//! The head document (plan contract 5.5): a stream's last sequence and its
//! most recent segments, newest last. Unknown keys are ignored when read.

use serde::{Deserialize, Serialize};

use crate::model::{ReplicaId, StreamId, canonical_bytes};

/// A head lists this many of its stream's newest segments.
pub(crate) const LISTED: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Head {
    pub stream: StreamId,
    pub replica: ReplicaId,
    pub last_seq: u64,
    pub segments: Vec<SegmentRef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SegmentRef {
    pub first: u64,
    pub last: u64,
    /// The segment's remote key.
    pub name: String,
}

impl Head {
    /// Canonical JSON, so equal heads are equal bytes.
    pub fn encode(&self) -> anyhow::Result<Vec<u8>> {
        Ok(canonical_bytes(&serde_json::to_value(self)?)?)
    }

    pub fn parse(bytes: &[u8]) -> anyhow::Result<Self> {
        Ok(serde_json::from_slice(bytes)?)
    }
}
