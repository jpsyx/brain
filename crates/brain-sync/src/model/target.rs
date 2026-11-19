use serde::{Deserialize, Serialize};

use super::codec::canonical_bytes;
use super::path::RelPath;

/// One independently mergeable thing (design 4.2).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    File(RelPath),
    Row {
        table: RelPath,
        row: String,
    },
    Field {
        table: RelPath,
        row: String,
        field: String,
    },
    Meta {
        path: RelPath,
        key: String,
    },
}

impl Target {
    /// The wire kinds, in the order the enum declares them.
    pub(crate) const KINDS: [&'static str; 4] = ["file", "row", "field", "meta"];

    /// The canonical bytes of this target, used as the ledger key.
    #[must_use]
    pub fn key(&self) -> String {
        let json = serde_json::to_value(self).expect("a target always serializes");
        let bytes = canonical_bytes(&json).expect("a target holds only strings");
        String::from_utf8(bytes).expect("canonical bytes are UTF-8")
    }

    /// The owning document: the table or metadata path. `None` for a file.
    #[must_use]
    pub const fn doc(&self) -> Option<&RelPath> {
        match self {
            Self::File(_) => None,
            Self::Row { table, .. } | Self::Field { table, .. } => Some(table),
            Self::Meta { path, .. } => Some(path),
        }
    }

    /// The field names a struct-shaped kind carries on the wire.
    pub(crate) fn fields_of(kind: &str) -> Option<&'static [&'static str]> {
        match kind {
            "row" => Some(&["table", "row"]),
            "field" => Some(&["table", "row", "field"]),
            "meta" => Some(&["path", "key"]),
            _ => None,
        }
    }
}
