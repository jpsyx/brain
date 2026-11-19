use serde::{Deserialize, Serialize};

use super::ids::Digest;

/// What a mutation sets its target to.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Value {
    Present,
    Deleted,
    Text(String),
    Blob { sha256: Digest, len: u64 },
}

impl Value {
    /// The wire kinds written as a bare string.
    pub(crate) const UNIT_KINDS: [&'static str; 2] = ["present", "deleted"];
    /// The wire kinds written as a one-key object.
    pub(crate) const OBJECT_KINDS: [&'static str; 2] = ["text", "blob"];

    /// The field names a struct-shaped kind carries on the wire.
    pub(crate) fn fields_of(kind: &str) -> Option<&'static [&'static str]> {
        (kind == "blob").then_some(&["sha256", "len"])
    }
}
